//! 木の形につながるジョイントの、同時の計算。
//!
//! ジョイントを1つずつ順に解くと、鎖の先に重い剛体があるときや、長い鎖では、少ない繰り返しで条件を満たせない。
//! 満たせないまま残った力積が次の計算でずれを広げ、鎖が激しく揺れたり、飛び散ったりする。そこで、輪を作らない
//! ジョイントを、連立方程式としてまとめて解く。葉から根へ順に消去するので、剛体の個数に比例する時間で済む。

use std::{cmp::Reverse, ops::Range};

use super::{
    joint::{Factor, JointRows, Targets},
    world::Body,
};

type Matrix = [[f64; 6]; 6];

/// 制限に触れている軸の組み合わせを探す回数の上限。
const MAX_SEARCH_NUM: usize = 24;

/// 木の中の、力で動く剛体。
struct Node {
    body: usize,
    /// 根の側の剛体の、[`Forest::nodes`]での番号。根の側が力で動かない剛体なら`None`。
    parent: Option<usize>,
    /// 根の側とつなぐジョイントの番号と、そのジョイントでこの剛体が何番目か。根なら`None`。
    link: Option<(usize, usize)>,
}

/// 剛体とジョイントのつながり方。剛体の姿勢では変わらない。
pub struct Forest {
    /// 同じ木の剛体は続けて並び、根の側の剛体が、葉の側の剛体より前にある。
    nodes: Vec<Node>,
    /// 木ごとの、`nodes`の範囲。力で動かない剛体につながる先は、枝ごとに別の木とみなす。
    trees: Vec<Range<usize>>,
    /// 輪を作るので、木に入れられないジョイントの番号。
    loops: Vec<usize>,
}

impl Forest {
    /// `joints`は、ジョイントごとの、剛体の番号と、範囲が1点に固定された軸の個数。
    pub fn new(is_dynamic: &[bool], joints: &[([usize; 2], usize)]) -> Self {
        // 力で動かない剛体は、まとめて1つの頂点とみなす。
        let ground = is_dynamic.len();
        let vertex = |body: usize| if is_dynamic[body] { body } else { ground };
        let mut groups: Vec<_> = (0..=ground).collect();
        let find = |groups: &mut Vec<usize>, mut index: usize| {
            while groups[index] != index {
                groups[index] = groups[groups[index]];
                index = groups[index];
            }
            index
        };
        // 強くつなぐジョイントを優先して、まとめて解く。
        let mut order: Vec<_> = (0..joints.len()).collect();
        order.sort_by_key(|&joint| Reverse(joints[joint].1));
        let mut neighbors = vec![Vec::new(); ground + 1];
        let mut loops = Vec::new();
        for joint in order {
            let [a, b] = joints[joint].0.map(vertex);
            let [group_a, group_b] = [a, b].map(|index| find(&mut groups, index));
            if group_a == group_b {
                loops.push(joint);
                continue;
            }
            groups[group_a] = group_b;
            neighbors[a].push((b, joint, 1));
            neighbors[b].push((a, joint, 0));
        }
        loops.sort_unstable();

        // 力で動かない剛体につながる剛体を、先に根にする。
        let grounded = neighbors[ground].iter().map(|&(body, joint, side)| Node {
            body,
            parent: None,
            link: Some((joint, side)),
        });
        let others = (0..ground).map(|body| Node {
            body,
            parent: None,
            link: None,
        });
        let mut nodes: Vec<Node> = Vec::new();
        let mut trees = Vec::new();
        let mut is_found = vec![false; ground];
        for root in grounded.chain(others) {
            // つなぐジョイントのない剛体は、解く必要がない。
            if is_found[root.body] || neighbors[root.body].is_empty() {
                continue;
            }
            is_found[root.body] = true;
            let start = nodes.len();
            nodes.push(root);
            let mut next = start;
            while let Some(node) = nodes.get(next) {
                for &(body, joint, side) in &neighbors[node.body] {
                    if body != ground && !is_found[body] {
                        is_found[body] = true;
                        nodes.push(Node {
                            body,
                            parent: Some(next),
                            link: Some((joint, side)),
                        });
                    }
                }
                next += 1;
            }
            trees.push(start..nodes.len());
        }
        Self {
            nodes,
            trees,
            loops,
        }
    }

    /// 木の中の、力で動く剛体の個数。
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// 輪を作るので、木に入れられないジョイントの番号。
    pub fn loops(&self) -> &[usize] {
        &self.loops
    }

    /// 剛体が今の姿勢にあるときの、計算の準備をする。`joints`は、番号の順に並ぶ、すべてのジョイント。
    pub fn solver(&self, bodies: &[Body], joints: &[JointRows]) -> ForestSolver<'_> {
        let elements = (self.nodes.iter())
            .map(|node| {
                let [child, parent] = node.link.map_or([[[0.0; 6]; 6]; 2], |(joint, side)| {
                    [side, 1 - side].map(|side| joints[joint].scaled_rows(bodies, side))
                });
                Element {
                    child,
                    parent,
                    sum: None,
                    inertia: None,
                    response: None,
                    solved: child,
                    toward_parent: [[0.0; 6]; 6],
                    is_changed: true,
                }
            })
            .collect();
        ForestSolver {
            forest: self,
            elements,
            unknowns: vec![Unknown::default(); self.nodes.len()],
            momenta: vec![[0.0; 6]; self.nodes.len()],
            changes: vec![[0.0; 6]; self.nodes.len()],
        }
    }
}

/// 剛体と、それを根の側とつなぐジョイントの、消去の途中の値。
///
/// 速度と力積は、質量と慣性モーメントが1になるように、剛体ごとに変えた座標で表す([`Body::scale_row`])。
struct Element {
    /// この剛体と、根の側の剛体の、速度に掛けるとジョイントの速度になる行列。
    child: Matrix,
    parent: Matrix,
    /// 葉の側の剛体が加える、動きにくさの和。
    sum: Option<Matrix>,
    /// 葉の側の剛体を含めた、動きにくさ。葉では、単位行列なので省く。
    inertia: Option<Factor>,
    /// ジョイントの力積に対する、ジョイントの速度の変化。
    response: Option<Factor>,
    /// ジョイントの各軸の力積が1のときの、この剛体の速度の変化。
    solved: Matrix,
    /// 根の側の剛体に加わる、動きにくさ。
    toward_parent: Matrix,
    /// 上の値を計算し直すか。
    is_changed: bool,
}

/// 1回の計算の間の、ジョイントの連立方程式。
pub struct ForestSolver<'a> {
    forest: &'a Forest,
    // 剛体ごとの値。`forest.nodes`と同じ順に並ぶ。
    elements: Vec<Element>,
    unknowns: Vec<Unknown>,
    /// 力積で加わる運動量。
    momenta: Vec<[f64; 6]>,
    /// 速度の変化。
    changes: Vec<[f64; 6]>,
}

/// 1つのジョイントの、解くための値。
#[derive(Clone, Copy, Default)]
struct Unknown {
    targets: Targets,
    ranges: [Option<[f64; 2]>; 6],
    /// 力積を加える前の速度。
    velocity: [f64; 6],
    /// 目標の速度との差。
    rest: [f64; 6],
    /// 加える力積。
    change: [f64; 6],
}

fn dot(a: &[f64; 6], b: &[f64; 6]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn transpose(matrix: &Matrix) -> Matrix {
    std::array::from_fn(|row| std::array::from_fn(|column| matrix[column][row]))
}

fn apply(matrix: &Matrix, vector: &[f64; 6]) -> [f64; 6] {
    matrix.map(|row| dot(&row, vector))
}

/// `matrix`を転置した行列と`vector`の積を、`sum`に加える。
fn add_transposed(sum: &mut [f64; 6], matrix: &Matrix, vector: &[f64; 6]) {
    for (row, value) in matrix.iter().zip(vector) {
        for (sum, element) in sum.iter_mut().zip(row) {
            *sum += element * value;
        }
    }
}

impl Element {
    fn update(&mut self, targets: Option<&Targets>, has_parent: bool) {
        self.is_changed = false;
        self.inertia = (self.sum.take()).map(|sum| Factor::new(&sum, &[1.0; 6], &[true; 6]));
        let Some(targets) = targets else {
            return;
        };
        if let Some(inertia) = &self.inertia {
            self.solved = transpose(&inertia.solve_columns(transpose(&self.child)));
        }
        let responses = self.child.map(|row| apply(&self.solved, &row));
        let response = Factor::new(&responses, &targets.softness, &targets.is_used);
        if has_parent {
            // 列は、根の側の剛体の速度の、各成分が1のときの力積。
            let pushes = response.solve_columns(self.parent);
            self.toward_parent = [[0.0; 6]; 6];
            for (parent, push) in self.parent.iter().zip(&pushes) {
                for (row, rate) in self.toward_parent.iter_mut().zip(parent) {
                    for (sum, push) in row.iter_mut().zip(push) {
                        *sum += push * rate;
                    }
                }
            }
        }
        self.response = Some(response);
    }

    fn solve_response(&self, values: [f64; 6]) -> [f64; 6] {
        match &self.response {
            Some(response) => response.solve(values),
            None => [0.0; 6],
        }
    }

    fn solve_inertia(&self, momentum: [f64; 6]) -> [f64; 6] {
        match &self.inertia {
            Some(inertia) => inertia.solve(momentum),
            None => momentum,
        }
    }
}

impl ForestSolver<'_> {
    /// すべてのジョイントの条件を同時に満たすように、力積を加える。木の剛体を解いた回数の合計を返す。
    ///
    /// `correction`は、[`JointRows::solve`]と同じ。
    pub fn solve(
        &mut self,
        bodies: &mut [Body],
        joints: &mut [JointRows],
        inverse_step: f64,
        correction: f64,
    ) -> usize {
        let forest = self.forest;
        for (unknown, node) in self.unknowns.iter_mut().zip(&forest.nodes) {
            if let Some((joint, _)) = node.link {
                unknown.ranges = joints[joint].ranges(inverse_step, correction);
                unknown.velocity = joints[joint].velocities(bodies);
            }
        }
        let mut num = 0;
        for tree in &forest.trees {
            for search in 0..MAX_SEARCH_NUM {
                num += tree.len();
                self.solve_states(tree.clone(), joints);
                // 同じ組み合わせを繰り返さないように、途中からは1つずつ変える。
                if !self.update_states(tree.clone(), joints, search >= MAX_SEARCH_NUM / 2) {
                    break;
                }
            }
        }
        for ((node, change), unknown) in
            (forest.nodes.iter().zip(&self.changes)).zip(&self.unknowns)
        {
            bodies[node.body].add_scaled(change);
            if let Some((joint, _)) = node.link {
                for (impulse, change) in joints[joint].impulses.iter_mut().zip(unknown.change) {
                    *impulse += change;
                }
            }
        }
        num
    }

    /// 求めた力積に合うように、制限に触れる軸を変える。変えたら`true`を返す。
    fn update_states(
        &mut self,
        tree: Range<usize>,
        joints: &mut [JointRows],
        changes_one: bool,
    ) -> bool {
        let mut is_changed = false;
        for index in tree.rev() {
            let node = &self.forest.nodes[index];
            let element = &mut self.elements[index];
            if let Some((joint, _)) = node.link
                && !(changes_one && is_changed)
            {
                let unknown = &self.unknowns[index];
                let joint = &mut joints[joint];
                let own = apply(&element.child, &self.changes[index]);
                let other = node.parent.map_or([0.0; 6], |parent| {
                    apply(&element.parent, &self.changes[parent])
                });
                let velocity =
                    std::array::from_fn(|axis| unknown.velocity[axis] + own[axis] + other[axis]);
                let impulses =
                    std::array::from_fn(|axis| joint.impulses[axis] + unknown.change[axis]);
                element.is_changed |=
                    joint.update_states(&velocity, &unknown.ranges, &impulses, changes_one);
            }
            if element.is_changed {
                is_changed = true;
                if let Some(parent) = node.parent {
                    self.elements[parent].is_changed = true;
                }
            }
        }
        is_changed
    }

    /// 今の`states`で決まる、剛体ごとの速度の変化と、ジョイントごとの力積の変化を求める。
    fn solve_states(&mut self, tree: Range<usize>, joints: &[JointRows]) {
        let nodes = &self.forest.nodes;
        self.momenta[tree.clone()].fill([0.0; 6]);
        for index in tree.clone().rev() {
            let node = &nodes[index];
            let unknown = &mut self.unknowns[index];
            if let Some((joint, _)) = node.link {
                unknown.targets = joints[joint].targets(&unknown.ranges);
            }
            let element = &mut self.elements[index];
            if element.is_changed {
                let targets = node.link.map(|_| &unknown.targets);
                element.update(targets, node.parent.is_some());
            }
            let Some((joint, _)) = node.link else {
                continue;
            };
            // 力積を加えない軸では、これまでに加えた分を取り除く。
            let targets = &unknown.targets;
            let impulses = &joints[joint].impulses;
            let known = std::array::from_fn(|axis| {
                if targets.is_used[axis] {
                    0.0
                } else {
                    -impulses[axis]
                }
            });
            add_transposed(&mut self.momenta[index], &element.child, &known);
            let velocity = apply(&element.solved, &self.momenta[index]);
            unknown.rest = std::array::from_fn(|axis| {
                if targets.is_used[axis] {
                    targets.velocity[axis]
                        - targets.softness[axis] * impulses[axis]
                        - unknown.velocity[axis]
                        - velocity[axis]
                } else {
                    0.0
                }
            });
            unknown.change = known;
            if let Some(parent) = node.parent {
                let mut push = element.solve_response(unknown.rest);
                for (push, known) in push.iter_mut().zip(known) {
                    *push += known;
                }
                add_transposed(&mut self.momenta[parent], &element.parent, &push);
                let toward_parent = element.toward_parent;
                let parent = &mut self.elements[parent];
                if parent.is_changed {
                    let sum = parent.sum.get_or_insert([[0.0; 6]; 6]);
                    for (sum, value) in
                        (sum.as_flattened_mut().iter_mut()).zip(toward_parent.as_flattened())
                    {
                        *sum += value;
                    }
                }
            }
        }
        for index in tree {
            let node = &nodes[index];
            let element = &self.elements[index];
            let mut momentum = self.momenta[index];
            if node.link.is_some() {
                let unknown = &mut self.unknowns[index];
                let mut rest = unknown.rest;
                if let Some(parent) = node.parent {
                    let velocity = apply(&element.parent, &self.changes[parent]);
                    for (rest, velocity) in rest.iter_mut().zip(velocity) {
                        *rest -= velocity;
                    }
                }
                let push = element.solve_response(rest);
                add_transposed(&mut momentum, &element.child, &push);
                for (change, push) in unknown.change.iter_mut().zip(push) {
                    *change += push;
                }
            }
            self.changes[index] = element.solve_inertia(momentum);
        }
    }
}
