//! モデルに取り付けたアニメーション。

use std::collections::{HashMap, HashSet};

use dxrust_core::math::MatrixD;

use super::{
    FramePose,
    blend_poses,
    key::{KeySpan, lerp},
    pose::AnimValues,
};
use crate::{Anim, AnimKeySet, AnimKeys, AnimSet, AnimTarget, Frame, ModelData, Shape};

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
    /// `Anim::key_sets`の番号と、それが動かす、このフレームの中でのシェイプの番号。シェイプの番号の順に並ぶ。
    shapes: Vec<(usize, usize)>,
    blend_rate: f32,
    /// `Some`なら、全体の時間の代わりに使う時間。
    time: Option<f32>,
}

/// [`AnimPlayback::pose`]が使い回す、計算したキーの値です。
///
/// 同じ動きに対応するフレームが多くても、同じ時刻のキーの値は、1回だけ計算します。
/// 時間を変えても、返す値は正しいままです。ただし、時刻ごとの値を持ち続けるので、メモリを増やさないように、
/// 時間を変えたら新しくします。
#[derive(Default)]
pub struct AnimPoseCache(HashMap<(usize, u32), AnimValues>);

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
        // 同じフレームに対応するフレームが多くても、1回だけ調べる。
        let mut shape_key_sets = HashMap::new();
        let frames = match_frames(target, source, name_check)
            .into_iter()
            .zip(&target.frames)
            .map(|(source_frame, frame)| {
                let anim = source_frame.and_then(|index: usize| anims[index]);
                FramePlayback {
                    anim,
                    shapes: anim.map_or_else(Vec::new, |anim| {
                        let shapes = &target.shapes[frame.shapes.clone()];
                        if shapes.is_empty() {
                            return Vec::new();
                        }
                        shape_key_sets
                            .entry(anim)
                            .or_insert_with(|| {
                                ShapeKeySets::new(source, &set.anims[anim], name_check)
                            })
                            .matches(shapes, name_check)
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
    /// `cache`には、同じ`source`と`self`でだけ使うものを渡します。
    ///
    /// # Panics
    ///
    /// `index`番目のフレームがないとき。
    pub fn pose(
        &self,
        source: &ModelData,
        index: usize,
        frame: &Frame,
        cache: &mut AnimPoseCache,
    ) -> Option<FramePose> {
        let anim = self.frames[index].anim?;
        let time = self.frame_time(index);
        let values = cache.0.entry((anim, time.to_bits())).or_insert_with(|| {
            let set = self.anim_set(source);
            AnimValues::new(set, &set.anims[anim], time)
        });
        Some(values.pose(frame))
    }

    /// `index`番目のフレームの中で`shape`番目のシェイプの、合成率を掛けた強さを返します。動かさないシェイプなら`None`です。
    pub(super) fn shape_rate(&self, source: &ModelData, index: usize, shape: usize) -> Option<f64> {
        let frame = &self.frames[index];
        // シェイプの番号の順に並んでいる。
        let position = (frame.shapes)
            .binary_search_by_key(&shape, |&(_, shape)| shape)
            .ok()?;
        let anim = &self.anim_set(source).anims[frame.anim?];
        let key_set = &anim.key_sets[frame.shapes[position].0];
        let KeySpan { now, next, rate } = key_set.span(self.frame_time(index))?;
        let keys = shape_keys(key_set)?;
        let value = lerp(keys[now].into(), keys[next].into(), rate);
        Some(value * f64::from(frame.blend_rate))
    }

    /// `frame`番目のフレームを動かす、`AnimSet::anims`の番号。
    pub(crate) fn anim(&self, frame: usize) -> Option<usize> {
        self.frames[frame].anim
    }

    fn anim_set<'a>(&self, source: &'a ModelData) -> &'a AnimSet {
        &source.anim_sets[self.anim_index]
    }
}

impl ModelData {
    /// 取り付けたすべてのアニメーションを合成した、フレームごとの、フレームの座標を親の座標に変える行列を返します。
    ///
    /// `anims`は、取り付けたアニメーションと、そのキーを持つモデルの組です。
    ///
    /// # Panics
    ///
    /// 別のモデルに取り付けたものか、[`AnimPlayback::new`]に渡したものと違うモデルを渡して、番号の表すものがないとき。
    pub fn anim_local_matrices(&self, anims: &[(&AnimPlayback, &ModelData)]) -> Vec<MatrixD> {
        let mut poses = Vec::with_capacity(anims.len());
        let mut caches: Vec<_> = anims.iter().map(|_| AnimPoseCache::default()).collect();
        let frames = self.frames.iter().enumerate();
        frames
            .map(|(index, frame)| {
                poses.clear();
                poses.extend(anims.iter().zip(&mut caches).filter_map(|(anim, cache)| {
                    let (playback, source) = anim;
                    let rate = playback.frame_blend_rate(index);
                    if rate == 0.0 {
                        return None;
                    }
                    Some((rate, playback.pose(source, index, frame, cache)?))
                }));
                blend_poses(&FramePose::new(frame), &poses)
            })
            .collect()
    }
}

/// 対応するものを探すための、名前か順番。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum MatchKey<'a> {
    Name(&'a str),
    Order(usize),
}

impl<'a> MatchKey<'a> {
    const fn new(name_check: bool, name: &'a str, order: usize) -> Self {
        if name_check {
            Self::Name(name)
        } else {
            Self::Order(order)
        }
    }
}

/// `target`のフレームごとに、対応する`source`のフレームの番号を返す。
fn match_frames(target: &ModelData, source: &ModelData, name_check: bool) -> Vec<Option<usize>> {
    // 親と、兄弟の中での名前か順番から、`source`のフレームの番号を引く表。同じ名前なら、最初のもの。
    let mut sources = HashMap::new();
    for (index, key) in sibling_keys(source, name_check).enumerate() {
        sources
            .entry((source.frames[index].parent, key))
            .or_insert(index);
    }
    let mut matches: Vec<Option<usize>> = Vec::with_capacity(target.frames.len());
    for (frame, key) in target.frames.iter().zip(sibling_keys(target, name_check)) {
        // 親は必ず子より前にある。親に対応するものがなければ、子も対応しない。
        let matched = match frame.parent.map(|parent| matches[parent]) {
            None => sources.get(&(None, key)),
            Some(Some(parent)) => sources.get(&(Some(parent), key)),
            Some(None) => None,
        };
        matches.push(matched.copied());
    }
    matches
}

/// フレームごとに、同じ親を持つフレームの中で対応を調べるための値を返す。
fn sibling_keys(model: &ModelData, name_check: bool) -> impl Iterator<Item = MatchKey<'_>> {
    let mut child_nums = HashMap::new();
    model.frames.iter().map(move |frame| {
        let order = child_nums.entry(frame.parent).or_insert(0);
        let key = MatchKey::new(name_check, &frame.name, *order);
        *order += 1;
        key
    })
}

/// 1つのフレームの動きのうち、シェイプを動かすキー。`Anim::key_sets`の番号を、シェイプの名前か順番から引く。
struct ShapeKeySets<'a>(HashMap<MatchKey<'a>, usize>);

impl<'a> ShapeKeySets<'a> {
    fn new(source: &'a ModelData, anim: &Anim, name_check: bool) -> Self {
        let shapes = &source.shapes[source.frames[anim.frame].shapes.clone()];
        // 同じシェイプを動かすキーが複数あれば、最後のものを使う。
        let mut last_key_sets = HashMap::new();
        for (index, key_set) in anim.key_sets.iter().enumerate() {
            if let AnimTarget::Shape(shape) = key_set.target
                && shape_keys(key_set).is_some_and(|keys| !keys.is_empty())
            {
                last_key_sets.insert(shape, index);
            }
        }
        // 長い名前でも時間がかからないように、名前はシェイプごとに1回だけ調べる。
        let mut key_sets = HashMap::new();
        for (shape, index) in last_key_sets {
            let key = MatchKey::new(name_check, &shapes[shape].name, shape);
            let last = key_sets.entry(key).or_insert(index);
            *last = index.max(*last);
        }
        Self(key_sets)
    }

    /// `shapes`を動かすキーの番号と、`shapes`の中での番号の組を返す。同じ名前のシェイプは、最初のものだけを動かす。
    fn matches(&self, shapes: &[Shape], name_check: bool) -> Vec<(usize, usize)> {
        if self.0.is_empty() {
            return Vec::new();
        }
        let mut used = HashSet::new();
        (shapes.iter().enumerate())
            .filter_map(|(index, shape)| {
                let key = MatchKey::new(name_check, &shape.name, index);
                let key_set = *self.0.get(&key)?;
                used.insert(key).then_some((key_set, index))
            })
            .collect()
    }
}

/// シェイプの強さのキー。
const fn shape_keys(key_set: &AnimKeySet) -> Option<&Vec<f32>> {
    match &key_set.keys {
        AnimKeys::Linear(keys) | AnimKeys::Flat(keys) => Some(keys),
        _ => None,
    }
}
