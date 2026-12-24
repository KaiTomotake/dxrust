//! モデルに取り付けたアニメーション。

use std::collections::HashMap;

use dxrust_core::math::MatrixD;

use super::{
    FramePose,
    blend_poses,
    key::{KeySpan, lerp},
};
use crate::{Anim, AnimKeys, AnimSet, AnimTarget, Frame, ModelData};

/// モデルに取り付けたアニメーションの、対応するフレームと、再生する時間や合成率です。DxLibの`MV1_MODEL_ANIMSET`に当たります。
///
/// キーは持ちません。`source`を受け取る関数には、[`Self::new`]に渡したものと同じモデルを渡します。
#[derive(Debug, Clone, PartialEq)]
pub struct AnimPlayback {
    anim_index: usize,
    max_time: f32,
    time: f32,
    blend_rate: f32,
    /// シェイプを動かすか。
    pub use_shape: bool,
    /// 取り付けたモデルのフレームごとの値。
    frames: Vec<FramePlayback>,
}

#[derive(Debug, Clone, PartialEq)]
struct FramePlayback {
    /// このフレームを動かす、`AnimSet::anims`の番号。
    anim: Option<usize>,
    /// `Anim::key_sets`の番号と、それが動かす、このフレームの中でのシェイプの番号。
    shapes: Vec<(usize, usize)>,
    blend_rate: f32,
    /// `Some`なら、全体の時間の代わりに使う時間。
    time: Option<f32>,
}

impl AnimPlayback {
    /// `source`の`anim_index`番目のアニメーションを、`target`に取り付けます。
    ///
    /// フレームは、最上位から、同じ親に対応する子どうしを対応させます。
    /// `name_check`なら名前が同じものを、そうでなければ同じ順番のものを対応させます。
    /// 対応するものがなければ、その子孫も動かしません。シェイプの対応のさせ方も同じです。
    ///
    /// # Panics
    ///
    /// `anim_index`番目のアニメーションがないとき。
    pub fn new(
        target: &ModelData,
        source: &ModelData,
        anim_index: usize,
        name_check: bool,
    ) -> Self {
        let set = &source.anim_sets[anim_index];
        // 同じフレームを動かすものが複数あれば、最後のものを使う。
        let mut anims = vec![None; source.frames.len()];
        for (index, anim) in set.anims.iter().enumerate() {
            anims[anim.frame] = Some(index);
        }
        let frames = match_frames(target, source, name_check)
            .into_iter()
            .zip(&target.frames)
            .map(|(source_frame, frame)| {
                let anim = source_frame.and_then(|index: usize| anims[index]);
                FramePlayback {
                    anim,
                    shapes: anim.map_or_else(Vec::new, |anim| {
                        match_shapes(target, frame, source, &set.anims[anim], name_check)
                    }),
                    blend_rate: 1.0,
                    time: None,
                }
            })
            .collect();
        Self {
            anim_index,
            max_time: set.max_time,
            time: 0.0,
            blend_rate: 1.0,
            use_shape: true,
            frames,
        }
    }

    /// アニメーションの番号。
    pub const fn anim_index(&self) -> usize {
        self.anim_index
    }

    /// アニメーションの全体の時間。
    pub const fn max_time(&self) -> f32 {
        self.max_time
    }

    /// 再生する時間。
    pub const fn time(&self) -> f32 {
        self.time
    }

    /// 再生する時間を設定します。0から全体の時間までの範囲に収めます。
    pub fn set_time(&mut self, time: f32) {
        self.time = self.clamp_time(time);
    }

    const fn clamp_time(&self, time: f32) -> f32 {
        // `max_time`が負や非数でも、panicしない。
        time.min(self.max_time).max(0.0)
    }

    /// `frame`番目のフレームで再生する時間。
    ///
    /// # Panics
    ///
    /// `frame`番目のフレームがないとき。
    pub fn frame_time(&self, frame: usize) -> f32 {
        self.frames[frame].time.unwrap_or(self.time)
    }

    /// `frame`番目のフレームだけで使う時間を設定します。`None`なら、全体の時間に戻します。
    ///
    /// 0から全体の時間までの範囲に収めます。`set_child`なら、すべての子孫にも設定します。
    ///
    /// # Panics
    ///
    /// `target`が取り付けたモデルではなく、`frame`番目のフレームがないとき。
    pub fn set_frame_time(
        &mut self,
        target: &ModelData,
        frame: usize,
        time: Option<f32>,
        set_child: bool,
    ) {
        let time = time.map(|time| self.clamp_time(time));
        for frame in self.family_mut(target, frame, set_child) {
            frame.time = time;
        }
    }

    /// 最後に設定した、全体の合成率。
    pub const fn blend_rate(&self) -> f32 {
        self.blend_rate
    }

    /// 合成率を、すべてのフレームに設定します。
    pub fn set_blend_rate(&mut self, rate: f32) {
        self.blend_rate = rate;
        for frame in &mut self.frames {
            frame.blend_rate = rate;
        }
    }

    /// `frame`番目のフレームの合成率。
    ///
    /// # Panics
    ///
    /// `frame`番目のフレームがないとき。
    pub fn frame_blend_rate(&self, frame: usize) -> f32 {
        self.frames[frame].blend_rate
    }

    /// `frame`番目のフレームの合成率を設定します。`set_child`なら、すべての子孫にも設定します。
    ///
    /// # Panics
    ///
    /// `target`が取り付けたモデルではなく、`frame`番目のフレームがないとき。
    pub fn set_frame_blend_rate(
        &mut self,
        target: &ModelData,
        frame: usize,
        rate: f32,
        set_child: bool,
    ) {
        for frame in self.family_mut(target, frame, set_child) {
            frame.blend_rate = rate;
        }
    }

    fn family_mut(
        &mut self,
        target: &ModelData,
        frame: usize,
        set_child: bool,
    ) -> &mut [FramePlayback] {
        let child_num = if set_child {
            target.frames[frame].total_child_num
        } else {
            0
        };
        &mut self.frames[frame..=frame + child_num]
    }

    /// 現在の時間の、`index`番目のフレーム`frame`の姿勢を返します。このアニメーションが動かさないフレームなら`None`です。
    ///
    /// # Panics
    ///
    /// `index`番目のフレームがないとき。
    pub fn pose(&self, source: &ModelData, index: usize, frame: &Frame) -> Option<FramePose> {
        let set = self.anim_set(source);
        let anim = &set.anims[self.frames[index].anim?];
        let time = self.frame_time(index);
        Some(FramePose::from_anim(set, anim, frame, time))
    }

    /// `index`番目のフレームのシェイプの番号(フレームの中での番号)と、合成率を掛けた強さを返します。
    pub(super) fn shape_rates(
        &self,
        source: &ModelData,
        index: usize,
    ) -> impl Iterator<Item = (usize, f64)> {
        let frame = &self.frames[index];
        let anim = frame.anim.map(|anim| &self.anim_set(source).anims[anim]);
        let time = self.frame_time(index);
        let mut rates = HashMap::new();
        for &(key_set, shape) in &frame.shapes {
            let Some(key_set) = anim.map(|anim| &anim.key_sets[key_set]) else {
                continue;
            };
            if let (AnimKeys::Linear(keys), Some(span)) = (&key_set.keys, key_set.span(time)) {
                let KeySpan { now, next, rate } = span;
                // 同じシェイプを動かすキーが複数あれば、最後のものを使う。
                rates.insert(shape, lerp(keys[now].into(), keys[next].into(), rate));
            }
        }
        let blend_rate = f64::from(frame.blend_rate);
        (rates.into_iter()).map(move |(shape, rate)| (shape, rate * blend_rate))
    }

    fn anim_set<'a>(&self, source: &'a ModelData) -> &'a AnimSet {
        &source.anim_sets[self.anim_index]
    }
}

impl ModelData {
    /// 取り付けたすべてのアニメーションを合成した、フレームごとの、フレームの座標を親の座標に変える行列を返します。
    ///
    /// `anims`は、取り付けたアニメーションと、そのキーを持つモデルの組です。
    pub fn anim_local_matrices(&self, anims: &[(&AnimPlayback, &ModelData)]) -> Vec<MatrixD> {
        let mut poses = Vec::with_capacity(anims.len());
        let frames = self.frames.iter().enumerate();
        frames
            .map(|(index, frame)| {
                poses.clear();
                poses.extend(anims.iter().filter_map(|(playback, source)| {
                    let rate = playback.frame_blend_rate(index);
                    if rate == 0.0 {
                        return None;
                    }
                    Some((rate, playback.pose(source, index, frame)?))
                }));
                blend_poses(&FramePose::new(frame), &poses)
            })
            .collect()
    }
}

/// `target`のフレームごとに、対応する`source`のフレームの番号を返す。
fn match_frames(target: &ModelData, source: &ModelData, name_check: bool) -> Vec<Option<usize>> {
    let mut matches = vec![None; target.frames.len()];
    // 対応を調べる兄弟の組。深い階層でもスタックがあふれないように、再帰しない。
    let mut siblings: Vec<(Vec<usize>, Vec<usize>)> =
        vec![(target.top_frames().collect(), source.top_frames().collect())];
    while let Some((targets, sources)) = siblings.pop() {
        let mut names = HashMap::new();
        if name_check {
            for &index in &sources {
                let name = source.frames[index].name.as_str();
                names.entry(name).or_insert(index);
            }
        }
        for (order, index) in targets.into_iter().enumerate() {
            let matched = if name_check {
                names.get(target.frames[index].name.as_str())
            } else {
                sources.get(order)
            };
            let Some(&matched) = matched else {
                continue;
            };
            matches[index] = Some(matched);
            siblings.push((
                target.children(index).collect(),
                source.children(matched).collect(),
            ));
        }
    }
    matches
}

/// `frame`に対応するアニメーション`anim`の、シェイプのキーと、`frame`の中でのシェイプの番号を返す。
fn match_shapes(
    target: &ModelData,
    frame: &Frame,
    source: &ModelData,
    anim: &Anim,
    name_check: bool,
) -> Vec<(usize, usize)> {
    let shapes = &target.shapes[frame.shapes.clone()];
    let source_shapes = &source.shapes[source.frames[anim.frame].shapes.clone()];
    let mut names = HashMap::new();
    if name_check {
        for (index, shape) in shapes.iter().enumerate() {
            names.entry(shape.name.as_str()).or_insert(index);
        }
    }
    (anim.key_sets.iter().enumerate())
        .filter_map(|(index, key_set)| {
            let AnimTarget::Shape(shape) = key_set.target else {
                return None;
            };
            let shape = if name_check {
                *names.get(source_shapes[shape].name.as_str())?
            } else {
                shape
            };
            (shape < shapes.len()).then_some((index, shape))
        })
        .collect()
}
