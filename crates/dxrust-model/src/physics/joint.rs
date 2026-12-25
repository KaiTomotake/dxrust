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
pub enum State {
    /// 制限に触れない。ばねがあれば、その力積が加わる。
    Free,
    /// 下限か上限に触れて、速度が決まる。
    Min,
    Max,
}

/// 軸ごとの、目標の速度と、ばねの柔らかさ。`is_used`が`false`の軸には、力積を加えない。
#[derive(Debug, Clone, Copy, Default)]
pub struct Targets {
    pub velocity: [f64; 6],
    pub softness: [f64; 6],
    pub is_used: [bool; 6],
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
    pub states: [State; 6],
    /// 前に解いたときの、力積が加わる軸と、その連立方程式の分解。
    factor: Option<([bool; 6], Factor)>,
}

impl JointRows {
    /// `states`は、前の計算の結果。力積は、前の計算の値を使わずに0から始める。輪を作るジョイントで前の値から始めると、
    /// 少ない繰り返しでは残る誤差が積み重なり、発散することがある。
    pub fn new(
        number: usize,
        rows: [Row; 6],
        limits: [Option<Limit>; 6],
        springs: [Option<Spring>; 6],
        states: [State; 6],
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
            impulses: [0.0; 6],
            rows,
            limits,
            springs,
            responses,
            states,
            factor: None,
        };
        for (state, limit) in joint.states.iter_mut().zip(&limits) {
            if limit.is_some_and(|limit| limit.is_fixed) {
                *state = State::Min;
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

    /// 軸ごとの、速度の下限と上限。`correction`は、[`JointRows::solve`]と同じ。
    pub fn ranges(&self, inverse_step: f64, correction: f64) -> [Option<[f64; 2]>; 6] {
        self.limits.map(|limit| {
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
        })
    }

    /// 軸ごとの、今の速度。
    pub fn velocities(&self, bodies: &[Body]) -> [f64; 6] {
        std::array::from_fn(|axis| self.rows[axis].velocity(bodies))
    }

    /// `side`番目の剛体の、[`Body::scale_row`]で変えた座標での速度に掛けると、軸ごとの速度になる行列。
    pub fn scaled_rows(&self, bodies: &[Body], side: usize) -> [[f64; 6]; 6] {
        let sign = if side == 0 { -1.0 } else { 1.0 };
        std::array::from_fn(|axis| {
            let row = &self.rows[axis];
            bodies[row.bodies[side]].scale_row(row.linear * sign, row.angular[side] * sign)
        })
    }

    /// 今の`states`で決まる、目標の速度。
    pub fn targets(&self, ranges: &[Option<[f64; 2]>; 6]) -> Targets {
        let mut targets = Targets::default();
        for axis in 0..6 {
            targets.velocity[axis] = match (self.states[axis], ranges[axis], self.springs[axis]) {
                (State::Min, Some([min, _]), _) => min,
                (State::Max, Some([_, max]), _) => max,
                (.., Some(spring)) => {
                    targets.softness[axis] = spring.softness;
                    -spring.bias
                }
                _ => continue,
            };
            targets.is_used[axis] = true;
        }
        targets
    }

    /// 6つの軸の条件を満たすように、力積を加える。
    ///
    /// `correction`は、範囲の外に出た分のうち、1回の計算で戻す割合。
    pub fn solve(&mut self, bodies: &mut [Body], inverse_step: f64, correction: f64) {
        let ranges = self.ranges(inverse_step, correction);
        // 力積を加えないときの速度。
        let free: [f64; 6] = std::array::from_fn(|axis| {
            self.rows[axis].velocity(bodies) - dot(&self.responses[axis], &self.impulses)
        });
        let mut impulses = self.impulses;
        for number in 0..MAX_SEARCH_NUM {
            impulses = self.solve_states(&free, &ranges);
            // 同じ組み合わせを繰り返さないように、途中からは1つずつ変える。
            let velocity =
                std::array::from_fn(|axis| free[axis] + dot(&self.responses[axis], &impulses));
            if !self.update_states(&velocity, &ranges, &impulses, number >= MAX_SEARCH_NUM / 2) {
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
        let Targets {
            velocity,
            softness,
            is_used,
        } = self.targets(ranges);
        let values = std::array::from_fn(|axis| {
            if is_used[axis] {
                velocity[axis] - free[axis]
            } else {
                0.0
            }
        });
        // ばねの柔らかさは軸ごとに決まるので、制限に触れる軸が同じなら、分解も同じになる。
        let key = std::array::from_fn(|axis| is_used[axis] && softness[axis] == 0.0);
        if self
            .factor
            .as_ref()
            .is_none_or(|(factored, _)| *factored != key)
        {
            let factor = Factor::new(&self.responses, &softness, &is_used);
            self.factor = Some((key, factor));
        }
        match &self.factor {
            Some((_, factor)) => factor.solve(values),
            None => values,
        }
    }

    /// 力積の合計を`impulses`にした結果に合うように、`states`を変える。変えたら`true`を返す。
    ///
    /// `velocity`は、その力積を加えた後の速度。
    pub fn update_states(
        &mut self,
        velocity: &[f64; 6],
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
            let velocity = velocity[axis];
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
pub struct Factor {
    /// 列ごとの、下三角行列の要素。使うのは、対角の要素より下だけ。
    columns: [[f64; 6]; 6],
    /// 対角の要素の逆数。計算に使わない軸では0。
    diagonal: [f64; 6],
}

impl Factor {
    /// `responses`の対角の要素に`softness`を足した行列を分解する。`is_used`が`false`の軸は除く。
    pub fn new(responses: &[[f64; 6]; 6], softness: &[f64; 6], is_used: &[bool; 6]) -> Self {
        // 列ごとに並べると、まとめて計算できる。
        let mut columns = [[0.0; 6]; 6];
        let mut diagonal = [0.0; 6];
        let mut values = [0.0; 6];
        for column in (0..6).filter(|&column| is_used[column]) {
            let mut products: [f64; 6] = std::array::from_fn(|row| {
                if is_used[row] {
                    responses[row][column]
                } else {
                    0.0
                }
            });
            for index in 0..column {
                let known = columns[index][column] * values[index];
                for (product, element) in products.iter_mut().zip(columns[index]) {
                    *product -= element * known;
                }
            }
            let value = products[column] + softness[column];
            // ほかの軸と向きがそろって、決められない軸は使わない。
            if value > responses[column][column] * 1e-9 {
                values[column] = value;
                diagonal[column] = 1.0 / value;
                columns[column] = products.map(|product| product / value);
            }
        }
        Self { columns, diagonal }
    }

    pub fn solve(&self, values: [f64; 6]) -> [f64; 6] {
        self.solve_columns(values.map(|value| [value]))
            .map(|[value]| value)
    }

    /// `values`の列ごとに解く。
    pub fn solve_columns<const N: usize>(&self, mut values: [[f64; N]; 6]) -> [[f64; N]; 6] {
        for (column, elements) in self.columns.iter().enumerate() {
            let known = values[column];
            for row in column + 1..6 {
                subtract(&mut values[row], &known, elements[row]);
            }
        }
        for (values, diagonal) in values.iter_mut().zip(self.diagonal) {
            for value in values {
                *value *= diagonal;
            }
        }
        for (column, elements) in self.columns.iter().enumerate().rev() {
            let mut rest = values[column];
            for row in column + 1..6 {
                subtract(&mut rest, &values[row], elements[row]);
            }
            values[column] = rest;
        }
        values
    }
}

/// `values`から、`known`の`rate`倍を引く。
fn subtract<const N: usize>(values: &mut [f64; N], known: &[f64; N], rate: f64) {
    for (value, known) in values.iter_mut().zip(known) {
        *value -= known * rate;
    }
}
