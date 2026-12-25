//! 1つのジョイントの、制限とばねの計算。

use super::world::{Body, Row};

/// 制限に触れている軸の組み合わせを探す回数の上限。
const MAX_SEARCH_NUM: usize = 16;

/// 1つの軸の制限。
#[derive(Debug, Clone, Copy)]
pub struct Limit {
    /// 下限からの長さと、上限までの長さ。範囲の外では負になる。
    pub room: [f64; 2],
    /// 位置の変わる速さに対する、[`Row::velocity`]の割合。
    pub rate: f64,
    /// 下限と上限が同じか。
    pub is_fixed: bool,
}

/// 固いばね。力積は、`-(速度 + bias) / softness`になる。
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub softness: f64,
    pub bias: f64,
}

/// 軸の速度の決まり方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// 制限に触れない。ばねがあれば、その力積が加わる。
    Free,
    /// 下限か上限に触れて、速度が決まる。
    Min,
    Max,
}

/// 6つの軸の制限とばね。
///
/// 軸の間の影響が大きいと、1つずつ順に力積を加える方法では、なかなか条件を満たさない。細長い形の剛体の端をつなぐと、
/// 移動を止める力積が剛体を大きく回すためである。そこで、6つの軸の力積を、連立方程式で同時に求める。
pub struct JointRows {
    /// ジョイントの番号。
    pub number: usize,
    /// これまでに加えた、軸ごとの力積の合計。
    pub impulses: [f64; 6],
    rows: [Row; 6],
    limits: [Option<Limit>; 6],
    springs: [Option<Spring>; 6],
    /// 列の軸の力積が1のときの、行の軸の速度の変化。
    responses: [[f64; 6]; 6],
    states: [State; 6],
    /// 前に解いたときの、力積が加わる軸と、その連立方程式の分解。
    factor: Option<([bool; 6], Factor)>,
}

impl JointRows {
    /// `impulses`は、前の計算の結果。
    pub fn new(
        number: usize,
        rows: [Row; 6],
        limits: [Option<Limit>; 6],
        springs: [Option<Spring>; 6],
        impulses: [f64; 6],
    ) -> Self {
        let responses = std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                let (row, column) = (&rows[i], &rows[j]);
                row.linear.dot(column.linear) * row.inverse_masses.iter().sum::<f64>()
                    + row.angular[0].dot(column.turned[0])
                    + row.angular[1].dot(column.turned[1])
            })
        });
        let mut joint = Self {
            number,
            impulses,
            rows,
            limits,
            springs,
            responses,
            states: [State::Free; 6],
            factor: None,
        };
        for axis in 0..6 {
            if limits[axis].is_some_and(|limit| limit.is_fixed) {
                joint.states[axis] = State::Min;
            }
        }
        joint
    }

    /// 軸ごとの力積を、剛体に加える。
    pub fn push(&self, bodies: &mut [Body], impulses: [f64; 6]) {
        for (row, impulse) in self.rows.iter().zip(impulses) {
            if impulse != 0.0 {
                row.push(bodies, impulse);
            }
        }
    }

    /// 今の速度で`step`秒動いた後の、制限までの長さにする。
    pub fn update_positions(&mut self, bodies: &[Body], step: f64) {
        for (limit, row) in self.limits.iter_mut().zip(&self.rows) {
            if let Some(limit) = limit {
                let motion = row.velocity(bodies) * step / limit.rate;
                limit.room[0] += motion;
                limit.room[1] -= motion;
            }
        }
    }

    /// `axis`番目の軸の、下限からの長さと、上限までの長さ。
    #[cfg(test)]
    pub fn room(&self, axis: usize) -> [f64; 2] {
        self.limits[axis].map_or([f64::INFINITY; 2], |limit| limit.room)
    }

    /// 6つの軸の条件を満たすように、力積を加える。
    ///
    /// `correction`は、範囲の外に出た分のうち、1回の計算で戻す割合。
    pub fn solve(&mut self, bodies: &mut [Body], inverse_step: f64, correction: f64) {
        // 軸ごとの、速度の下限と上限。
        let ranges = self.limits.map(|limit| {
            let limit = limit?;
            let speed = |room: f64| {
                let rate = if room < 0.0 || limit.is_fixed {
                    correction
                } else {
                    1.0
                };
                room * rate * inverse_step * limit.rate
            };
            Some([-speed(limit.room[0]), speed(limit.room[1])])
        });
        // 力積を加えないときの速度。
        let free: [f64; 6] = std::array::from_fn(|axis| {
            self.rows[axis].velocity(bodies) - dot(&self.responses[axis], &self.impulses)
        });
        let mut impulses = self.impulses;
        for number in 0..MAX_SEARCH_NUM {
            impulses = self.solve_states(&free, &ranges);
            // 同じ組み合わせを繰り返さないように、途中からは1つずつ変える。
            if !self.update_states(&free, &ranges, &impulses, number >= MAX_SEARCH_NUM / 2) {
                break;
            }
        }
        if impulses.iter().all(|impulse| impulse.is_finite()) {
            let differences = std::array::from_fn(|axis| impulses[axis] - self.impulses[axis]);
            self.push(bodies, differences);
            self.impulses = impulses;
        }
    }

    /// 今の`states`で決まる力積。
    fn solve_states(&mut self, free: &[f64; 6], ranges: &[Option<[f64; 2]>; 6]) -> [f64; 6] {
        let mut softness = [0.0; 6];
        let mut is_pushed = [true; 6];
        let mut values = [0.0; 6];
        for axis in 0..6 {
            let target = match (self.states[axis], ranges[axis], self.springs[axis]) {
                (State::Min, Some([min, _]), _) => min,
                (State::Max, Some([_, max]), _) => max,
                (.., Some(spring)) => {
                    softness[axis] = spring.softness;
                    -spring.bias
                }
                _ => {
                    is_pushed[axis] = false;
                    continue;
                }
            };
            values[axis] = target - free[axis];
        }
        // ばねの柔らかさは軸ごとに決まるので、制限に触れる軸が同じなら、分解も同じになる。
        let key = std::array::from_fn(|axis| is_pushed[axis] && softness[axis] == 0.0);
        if self
            .factor
            .as_ref()
            .is_none_or(|(factored, _)| *factored != key)
        {
            let factor = Factor::new(&self.responses, &softness, &is_pushed);
            self.factor = Some((key, factor));
        }
        match &self.factor {
            Some((_, factor)) => factor.solve(values),
            None => values,
        }
    }

    /// `impulses`を加えた結果に合うように、`states`を変える。変えたら`true`を返す。
    fn update_states(
        &mut self,
        free: &[f64; 6],
        ranges: &[Option<[f64; 2]>; 6],
        impulses: &[f64; 6],
        changes_one: bool,
    ) -> bool {
        let mut is_changed = false;
        for axis in 0..6 {
            let (Some(limit), Some([min, max])) = (self.limits[axis], ranges[axis]) else {
                continue;
            };
            if limit.is_fixed {
                continue;
            }
            let velocity = free[axis] + dot(&self.responses[axis], impulses);
            // 制限が加えた力積。ばねの力積は除く。
            let push = impulses[axis]
                + self.springs[axis]
                    .map_or(0.0, |spring| (velocity + spring.bias) / spring.softness);
            let margin = 1e-9 * (1.0 + velocity.abs());
            let next = match self.states[axis] {
                State::Free if velocity < min - margin => State::Min,
                State::Free if velocity > max + margin => State::Max,
                State::Min if push < 0.0 => State::Free,
                State::Max if push > 0.0 => State::Free,
                state => state,
            };
            if next != self.states[axis] {
                self.states[axis] = next;
                is_changed = true;
                if changes_one {
                    break;
                }
            }
        }
        is_changed
    }
}

fn dot(a: &[f64; 6], b: &[f64; 6]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// 対称な行列の、下三角行列と対角行列への分解。
struct Factor {
    /// 対角の要素より左の要素。
    lower: [[f64; 6]; 6],
    /// 対角の要素の逆数。計算に使わない軸では0。
    diagonal: [f64; 6],
}

impl Factor {
    /// `responses`の対角の要素に`softness`を足した行列を分解する。`is_used`が`false`の軸は除く。
    fn new(responses: &[[f64; 6]; 6], softness: &[f64; 6], is_used: &[bool; 6]) -> Self {
        let mut lower = [[0.0; 6]; 6];
        let mut diagonal = [0.0; 6];
        let mut values = [0.0; 6];
        for row in (0..6).filter(|&row| is_used[row]) {
            for column in (0..row).filter(|&column| is_used[column]) {
                let known: f64 = (0..column)
                    .map(|index| lower[row][index] * lower[column][index] * values[index])
                    .sum();
                lower[row][column] = (responses[row][column] - known) * diagonal[column];
            }
            let known: f64 = (0..row)
                .map(|index| lower[row][index] * lower[row][index] * values[index])
                .sum();
            let value = responses[row][row] + softness[row] - known;
            // ほかの軸と向きがそろって、決められない軸は使わない。
            if value > responses[row][row] * 1e-9 {
                values[row] = value;
                diagonal[row] = 1.0 / value;
            }
        }
        Self { lower, diagonal }
    }

    fn solve(&self, mut values: [f64; 6]) -> [f64; 6] {
        for row in 0..6 {
            for column in 0..row {
                values[row] -= self.lower[row][column] * values[column];
            }
        }
        for (value, diagonal) in values.iter_mut().zip(self.diagonal) {
            *value *= diagonal;
        }
        for row in (0..6).rev() {
            for column in row + 1..6 {
                values[row] -= self.lower[column][row] * values[column];
            }
        }
        values
    }
}
