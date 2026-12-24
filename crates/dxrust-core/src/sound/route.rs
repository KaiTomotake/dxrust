//! 再生する順路。ループと、つなげた音の繰り返しを扱う。

use std::{ops::Range, sync::Arc};

use super::loop_area::LoopArea;

/// つなげた音の1つが占める範囲。位置は、決まった回数の繰り返しをすべて並べた音の中で数える。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamSection {
    pub(super) start: u64,
    /// 繰り返しも含めた終わり。
    pub(super) end: u64,
    /// 1回分の長さ。0にはならない。
    pub(super) len: u64,
    /// 再生を抜けるように求められるまで、繰り返し続ける。
    pub(super) infinite: bool,
}

/// まっすぐに再生する範囲の終わりと、その次に再生する位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Leg {
    end: u64,
    /// `None`なら、再生を終える。
    next: Option<u64>,
}

/// 再生を折り返す位置と、終える位置を決める設定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Route {
    pub(super) total: u64,
    pub(super) area: LoopArea,
    /// 全体を繰り返す。
    pub(super) looping: bool,
    /// 今の周回の終わりで、繰り返しを抜ける。
    pub(super) leaving: bool,
    pub(super) sections: Arc<[StreamSection]>,
}

impl Route {
    fn leg(&self, position: u64) -> Leg {
        if self.area != LoopArea::default() || self.sections.is_empty() {
            let restart = self.area.start.or(self.looping.then_some(0));
            return Leg {
                end: self.area.end.map_or(self.total, |end| end.min(self.total)),
                next: restart.filter(|_| !self.leaving),
            };
        }
        let current = self
            .sections
            .partition_point(|section| section.end <= position);
        let rest = &self.sections[current..];
        if self.leaving {
            let Some(section) = rest.first() else {
                return Leg {
                    end: self.total,
                    next: None,
                };
            };
            let passed = (position - section.start) % section.len;
            return Leg {
                end: position - passed + section.len,
                // 残りの回数を飛ばして、次の音に移る。
                next: Some(section.end).filter(|&end| end < self.total),
            };
        }
        if let Some(section) = rest.iter().find(|section| section.infinite) {
            return Leg {
                end: section.end,
                next: Some(section.start),
            };
        }
        // 終わりのない繰り返しを含む音は、そこを抜けた後、全体を繰り返さない。
        let repeats = self.looping && !self.sections.iter().any(|section| section.infinite);
        Leg {
            end: self.total,
            next: repeats.then_some(0),
        }
    }

    /// `position`から`count`サンプル進んだ位置。再生を終えたら`Err`で終わりの位置を返す。
    ///
    /// ループ範囲の終わり以降の位置は、終わりに達したものとみなす。
    pub(super) fn advance(&self, mut position: u64, mut count: u128) -> Result<u64, u64> {
        loop {
            let leg = self.leg(position);
            let rest = u128::from(leg.end.saturating_sub(position));
            if count < rest {
                return Ok(position + count as u64);
            }
            count -= rest;
            match leg.next {
                // 前に戻ると、同じ範囲を繰り返す。
                Some(next) if next < leg.end => {
                    return Ok(next + (count % u128::from(leg.end - next)) as u64);
                }
                Some(next) if next > position => position = next,
                _ => return Err(leg.end),
            }
        }
    }
}

/// これから再生する位置と順路です。[`SampleSource::plan`](super::SampleSource::plan)で、供給元に伝えます。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayPlan {
    pub(super) position: u64,
    pub(super) route: Route,
    /// 再生する周波数(Hz)。
    pub(super) frequency: u32,
}

impl PlayPlan {
    /// これから再生する`count`サンプルの範囲を、再生する順に返す。繰り返しは、1周分だけを返す。
    pub(super) fn ranges(&self, count: u64) -> Vec<Range<u64>> {
        let mut ranges = Vec::new();
        let mut position = self.position;
        let mut rest = count;
        loop {
            let leg = self.route.leg(position);
            let len = leg.end.saturating_sub(position).min(rest);
            ranges.push(position..position + len);
            rest -= len;
            if rest == 0 {
                break;
            }
            match leg.next {
                Some(next) if next < leg.end => {
                    ranges.push(next..leg.end.min(next.saturating_add(rest)));
                    break;
                }
                Some(next) if next > position => position = next,
                _ => break,
            }
        }
        ranges.retain(|range| !range.is_empty());
        ranges
    }

    /// `other`と同じ範囲を、同じ順に再生するか。まっすぐに再生する範囲の中での位置の違いは問わない。
    pub(super) fn follows_same_path(&self, other: &Self) -> bool {
        self.frequency == other.frequency
            && self.route == other.route
            && self.route.leg(self.position) == self.route.leg(other.position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(total: u64, area: LoopArea, looping: bool) -> Route {
        Route {
            total,
            area,
            looping,
            leaving: false,
            sections: Arc::default(),
        }
    }

    #[test]
    fn 折り返しながら進む() {
        let route = route(12, (4..10).into(), false);
        for (position, count, expected) in [
            (0, 0, 0),
            (0, 9, 9),
            (0, 10, 4),
            (9, 1, 4),
            (9, 7, 4),
            (9, 6, 9),
            (0, 1_000_001, 5),
            // 終わり以降の位置からは、すぐに戻る。
            (10, 0, 4),
            (12, 0, 4),
            (12, 1, 5),
        ] {
            assert_eq!(
                route.advance(position, count),
                Ok(expected),
                "{position}+{count}"
            );
        }
    }

    #[test]
    fn 戻る位置がなければ終わる() {
        let area = LoopArea {
            start: None,
            end: Some(10),
        };
        let route_10 = route(12, area, false);
        assert_eq!(route_10.advance(0, 9), Ok(9));
        assert_eq!(route_10.advance(0, 10), Err(10));
        assert_eq!(route_10.advance(0, u128::from(u64::MAX) * 2), Err(10));
        assert_eq!(route_10.advance(11, 0), Err(10));
        // 長さが0の音は、繰り返せない。
        let empty = route(0, LoopArea::default(), true);
        assert_eq!(empty.advance(0, 0), Err(0));
    }

    /// 長さ3の音を1回、長さ2の音を3回、長さ4の音を限りなく、長さ5の音を2回、長さ1の音を限りなく。
    fn sections() -> Route {
        let mut start = 0;
        let sections = [
            (3, 1, false),
            (2, 3, false),
            (4, 1, true),
            (5, 2, false),
            (1, 1, true),
        ]
        .map(|(len, count, infinite)| {
            let section = StreamSection {
                start,
                end: start + len * count,
                len,
                infinite,
            };
            start = section.end;
            section
        });
        Route {
            sections: sections.into(),
            ..route(start, LoopArea::default(), false)
        }
    }

    #[test]
    fn 終わりのない繰り返しにとどまる() {
        for looping in [false, true] {
            let route = Route {
                looping,
                ..sections()
            };
            for (position, count, expected) in [
                (0, 8, 8),
                (0, 12, 12),
                (0, 13, 9),
                (0, 1_000_000, 9 + (1_000_000 - 9) % 4),
                (12, 1, 9),
                // その後の位置からは、次の繰り返しまで進む。
                (13, 9, 22),
                (13, 10, 23),
                (13, 11, 23),
                (23, 5, 23),
            ] {
                let result = route.advance(position, count);
                assert_eq!(result, Ok(expected), "{position}+{count}");
            }
            assert_eq!(route.advance(24, 0), Err(24));
        }
    }

    #[test]
    fn 残りの回数を飛ばして繰り返しを抜ける() {
        let route = Route {
            leaving: true,
            looping: true,
            ..sections()
        };
        for (position, count, expected) in [
            (0, 2, Ok(2)),
            (0, 3, Ok(3)),
            (3, 1, Ok(4)),
            // 1回目の終わりから、次の音の先頭に移る。
            (3, 2, Ok(9)),
            (5, 2, Ok(9)),
            (6, 1, Ok(9)),
            (8, 1, Ok(9)),
            (10, 2, Ok(12)),
            (10, 3, Ok(13)),
            // 1回目の終わりの18から、最後の音の23に移る。
            (13, 5, Ok(23)),
            (18, 4, Ok(22)),
        ] {
            assert_eq!(
                route.advance(position, count),
                expected,
                "{position}+{count}"
            );
        }
        // 3 + 2 + 4 + 5 + 1サンプルで終わる。
        assert_eq!(route.advance(0, 14), Ok(23));
        assert_eq!(route.advance(0, 15), Err(24));
        assert_eq!(route.advance(24, 0), Err(24));
    }

    #[test]
    fn 決まった回数の後に全体を繰り返す() {
        let mut route = sections();
        let sections: Vec<_> = route.sections[..2].to_vec();
        route.sections = sections.into();
        route.total = 9;
        assert_eq!(route.advance(0, 9), Err(9));
        route.looping = true;
        assert_eq!(route.advance(0, 9), Ok(0));
        assert_eq!(route.advance(4, 9 + 7), Ok(2));
    }

    #[test]
    fn ループ範囲を音ごとの繰り返しより優先する() {
        let route = Route {
            area: (2..20).into(),
            ..sections()
        };
        assert_eq!(route.advance(0, 19), Ok(19));
        assert_eq!(route.advance(0, 20), Ok(2));
    }

    #[test]
    fn これから再生する範囲を順に返す() {
        let ranges = |position, count, route: &Route| {
            PlayPlan {
                position,
                route: route.clone(),
                frequency: 1,
            }
            .ranges(count)
            .into_iter()
            .map(|range| (range.start, range.end))
            .collect::<Vec<_>>()
        };
        let whole = route(10, LoopArea::default(), false);
        assert_eq!(ranges(4, 3, &whole), [(4, 7)]);
        assert_eq!(ranges(4, 100, &whole), [(4, 10)]);
        assert_eq!(ranges(10, 100, &whole), []);
        assert_eq!(ranges(0, 100, &route(0, LoopArea::default(), true)), []);
        let looping = route(10, (2..8).into(), false);
        assert_eq!(ranges(4, 4, &looping), [(4, 8)]);
        assert_eq!(ranges(4, 5, &looping), [(4, 8), (2, 3)]);
        // 1周より先は、同じ範囲になる。
        assert_eq!(ranges(4, u64::MAX, &looping), [(4, 8), (2, 8)]);
        assert_eq!(ranges(9, 3, &looping), [(2, 5)]);
        let mut route = sections();
        assert_eq!(ranges(1, 100, &route), [(1, 13), (9, 13)]);
        route.leaving = true;
        assert_eq!(
            ranges(5, 100, &route),
            [(5, 7), (9, 13), (13, 18), (23, 24)]
        );
        assert_eq!(ranges(5, 4, &route), [(5, 7), (9, 11)]);
    }
}
