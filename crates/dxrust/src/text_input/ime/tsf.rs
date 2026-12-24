//! TSFからの、変換候補の取得。
//!
//! 候補を表示するウィンドウをIMEに出させず、候補の一覧だけを受け取る。

use std::{
    cell::RefCell,
    mem::ManuallyDrop,
    rc::Rc,
    thread::{self, ThreadId},
};

use windows::{
    Win32::{
        Foundation::RPC_E_WRONG_THREAD,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::TextServices::{
            CLSID_TF_ThreadMgr,
            ITfCandidateListUIElement,
            ITfSource,
            ITfThreadMgrEx,
            ITfUIElementMgr,
            ITfUIElementSink,
            ITfUIElementSink_Impl,
            TF_TMAE_UIELEMENTENABLEDONLY,
        },
    },
    core::{BOOL, Interface as _, implement},
};

use super::composition::Candidates;
use crate::{
    com::Com,
    error::{OsError, OsResultExt as _},
};

/// 表示している候補の一覧。後から表示されたものほど後ろに置く。
#[derive(Debug, Default)]
struct Elements(Vec<(u32, Candidates)>);

impl Elements {
    fn update(&mut self, id: u32, candidates: Candidates) {
        match self.0.iter_mut().find(|(other, _)| *other == id) {
            Some((_, old)) => *old = candidates,
            None => self.0.push((id, candidates)),
        }
    }

    fn remove(&mut self, id: u32) {
        self.0.retain(|(other, _)| *other != id);
    }

    fn current(&self) -> Option<&Candidates> {
        self.0.last().map(|(_, candidates)| candidates)
    }
}

/// 作ったスレッドだけで使える値。ほかのスレッドで破棄すると、中身を解放せずに残す。
struct ThreadBound<T> {
    thread: ThreadId,
    value: ManuallyDrop<T>,
}

// SAFETY: `get`と`Drop`が、作ったスレッドであることを確かめてから、`value`を使う。
unsafe impl<T> Send for ThreadBound<T> {}
// SAFETY: `Send`と同じ。
unsafe impl<T> Sync for ThreadBound<T> {}

impl<T> ThreadBound<T> {
    fn new(value: T) -> Self {
        Self {
            thread: thread::current().id(),
            value: ManuallyDrop::new(value),
        }
    }

    /// 値を返す。ほかのスレッドでは`None`を返す。
    fn get(&self) -> Option<&T> {
        (self.thread == thread::current().id()).then_some(&*self.value)
    }
}

impl<T> Drop for ThreadBound<T> {
    fn drop(&mut self) {
        if self.thread == thread::current().id() {
            // SAFETY: 破棄の処理の中で、1回だけ解放し、この後は使わない。
            unsafe { ManuallyDrop::drop(&mut self.value) };
        }
    }
}

/// 候補の一覧の変化を受け取る。
///
/// TSFは、`ActivateEx`を呼んだスレッドだけで呼び出す。`#[implement]`が`Send`と`Sync`を求めるため、そのことを実行時に確かめる。
#[implement(ITfUIElementSink, Agile = false)]
struct Sink(ThreadBound<SinkState>);

struct SinkState {
    manager: ITfUIElementMgr,
    elements: Rc<RefCell<Elements>>,
}

impl Sink {
    fn state(&self) -> windows::core::Result<&SinkState> {
        self.0.get().ok_or_else(|| RPC_E_WRONG_THREAD.into())
    }
}

impl SinkState {
    /// `id`が候補の一覧なら、読み取って`true`を返す。
    fn read(&self, id: u32) -> windows::core::Result<bool> {
        // SAFETY: TSFから受け取った番号を渡すだけである。
        let element = unsafe { self.manager.GetUIElement(id) }?;
        let Ok(list) = element.cast::<ITfCandidateListUIElement>() else {
            return Ok(false);
        };
        // 読み取る間は、借用を残さない。
        let candidates = read_candidates(&list).unwrap_or_default();
        self.elements.borrow_mut().update(id, candidates);
        Ok(true)
    }
}

/// 読み取る候補の数の上限。誤った数を返すIMEのために、限りなく読み続けるのを防ぐ。
const MAX_CANDIDATES: u32 = 0x1_0000;

fn read_candidates(list: &ITfCandidateListUIElement) -> windows::core::Result<Candidates> {
    // SAFETY: 値を取得するだけである。
    let count = unsafe { list.GetCount() }?.min(MAX_CANDIDATES);
    // SAFETY: 同上。選んでいる候補が分からなくても、一覧は表示する。
    let selected = unsafe { list.GetSelection() }.unwrap_or(0);
    let strings = (0..count)
        .map(|index| {
            // SAFETY: 番号は、候補の数より小さい。
            let string = unsafe { list.GetString(index) };
            // 読めない候補は、空の文字列とみなす。
            string.map_or_else(
                |_| String::new(),
                |string| String::from_utf16_lossy(&string),
            )
        })
        .collect();
    Ok(Candidates::new(strings, selected as usize))
}

impl ITfUIElementSink_Impl for Sink_Impl {
    fn BeginUIElement(&self, id: u32, show: *mut BOOL) -> windows::core::Result<()> {
        if self.state()?.read(id)? && !show.is_null() {
            // SAFETY: TSFが、書き込み可能な領域を渡す。候補の一覧は、dxrustが描く。
            unsafe { show.write(false.into()) };
        }
        Ok(())
    }

    fn UpdateUIElement(&self, id: u32) -> windows::core::Result<()> {
        self.state()?.read(id).map(drop)
    }

    fn EndUIElement(&self, id: u32) -> windows::core::Result<()> {
        self.state()?.elements.borrow_mut().remove(id);
        Ok(())
    }
}

/// このスレッドのTSF。破棄すると、使うのをやめる。
pub(super) struct Tsf {
    manager: ITfThreadMgrEx,
    source: ITfSource,
    cookie: u32,
    elements: Rc<RefCell<Elements>>,
    _com: Rc<Com>,
}

impl Tsf {
    pub(super) fn new(com: Rc<Com>) -> Result<Self, OsError> {
        // SAFETY: このスレッドのCOMは初期化されていて、`com`が、この値より後まで保つ。
        let manager: ITfThreadMgrEx =
            unsafe { CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER) }
                .os("CoCreateInstance(CLSID_TF_ThreadMgr)")?;
        let elements = Rc::default();
        let sink: ITfUIElementSink = Sink(ThreadBound::new(SinkState {
            manager: manager.cast().os("QueryInterface(ITfUIElementMgr)")?,
            elements: Rc::clone(&elements),
        }))
        .into();
        let source: ITfSource = manager.cast().os("QueryInterface(ITfSource)")?;

        let mut client_id = 0;
        // SAFETY: `client_id`は書き込み可能である。成功したら、`Drop`か下の処理で`Deactivate`を呼ぶ。
        unsafe { manager.ActivateEx(&mut client_id, TF_TMAE_UIELEMENTENABLEDONLY) }
            .os("ITfThreadMgrEx::ActivateEx")?;
        // SAFETY: `sink`は、渡したIIDのインターフェイスである。TSFが参照を持ち、`Drop`で手放させる。
        let cookie = unsafe { source.AdviseSink(&ITfUIElementSink::IID, &sink) };
        match cookie.os("ITfSource::AdviseSink") {
            Ok(cookie) => Ok(Self {
                manager,
                source,
                cookie,
                elements,
                _com: com,
            }),
            Err(error) => {
                // SAFETY: 成功した`ActivateEx`に対応する。
                let _ = unsafe { manager.Deactivate() };
                Err(error)
            }
        }
    }

    pub(super) fn candidates(&self) -> Option<Candidates> {
        self.elements.borrow().current().cloned()
    }

    #[cfg(feature = "testing")]
    pub(super) fn set_candidates(&self, candidates: Candidates) {
        self.elements.borrow_mut().update(u32::MAX, candidates);
    }

    /// 読み取った候補を捨てる。
    pub(super) fn clear(&self) {
        self.elements.take();
    }
}

impl Drop for Tsf {
    fn drop(&mut self) {
        // SAFETY: 成功した`AdviseSink`と`ActivateEx`に、1対1で対応する。`Dx`は`Send`でないため、
        // 同じスレッドで呼ばれる。終了処理なので、失敗しても、できることはない。
        unsafe {
            let _ = self.source.UnadviseSink(self.cookie);
            let _ = self.manager.Deactivate();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use windows::{
        Win32::{
            Foundation::{E_FAIL, E_NOTIMPL},
            UI::TextServices::{
                IEnumTfUIElements,
                ITfCandidateListUIElement_Impl,
                ITfDocumentMgr,
                ITfUIElement,
                ITfUIElement_Impl,
                ITfUIElementMgr_Impl,
            },
        },
        core::{BSTR, GUID, Ref, Result},
    };

    use super::*;

    /// 候補の一覧。`None`の候補は取得できない。
    #[implement(ITfCandidateListUIElement, ITfUIElement)]
    struct List {
        count: Option<u32>,
        strings: Vec<Option<&'static str>>,
        selected: Option<u32>,
    }

    impl ITfUIElement_Impl for List_Impl {
        fn GetDescription(&self) -> Result<BSTR> {
            Err(E_NOTIMPL.into())
        }

        fn GetGUID(&self) -> Result<GUID> {
            Err(E_NOTIMPL.into())
        }

        fn Show(&self, _: BOOL) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn IsShown(&self) -> Result<BOOL> {
            Err(E_NOTIMPL.into())
        }
    }

    impl ITfCandidateListUIElement_Impl for List_Impl {
        fn GetUpdatedFlags(&self) -> Result<u32> {
            Err(E_NOTIMPL.into())
        }

        fn GetDocumentMgr(&self) -> Result<ITfDocumentMgr> {
            Err(E_NOTIMPL.into())
        }

        fn GetCount(&self) -> Result<u32> {
            self.count.ok_or_else(|| E_FAIL.into())
        }

        fn GetSelection(&self) -> Result<u32> {
            self.selected.ok_or_else(|| E_FAIL.into())
        }

        fn GetString(&self, index: u32) -> Result<BSTR> {
            let string = self.strings.get(index as usize).copied().flatten();
            string.map(BSTR::from).ok_or_else(|| E_FAIL.into())
        }

        fn GetPageIndex(&self, _: *mut u32, _: u32, _: *mut u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn SetPageIndex(&self, _: *const u32, _: u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn GetCurrentPage(&self) -> Result<u32> {
            Err(E_NOTIMPL.into())
        }
    }

    /// 候補の一覧ではない要素。
    #[implement(ITfUIElement)]
    struct Other;

    impl ITfUIElement_Impl for Other_Impl {
        fn GetDescription(&self) -> Result<BSTR> {
            Err(E_NOTIMPL.into())
        }

        fn GetGUID(&self) -> Result<GUID> {
            Err(E_NOTIMPL.into())
        }

        fn Show(&self, _: BOOL) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn IsShown(&self) -> Result<BOOL> {
            Err(E_NOTIMPL.into())
        }
    }

    type ElementMap = Rc<RefCell<HashMap<u32, ITfUIElement>>>;

    /// `ElementMap`の要素を返す、要素の管理者。
    #[implement(ITfUIElementMgr, Agile = false)]
    struct Manager(ThreadBound<ElementMap>);

    impl ITfUIElementMgr_Impl for Manager_Impl {
        fn BeginUIElement(&self, _: Ref<ITfUIElement>, _: *mut BOOL, _: *mut u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn UpdateUIElement(&self, _: u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn EndUIElement(&self, _: u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn GetUIElement(&self, id: u32) -> Result<ITfUIElement> {
            let elements = self.0.get().unwrap().borrow();
            elements.get(&id).cloned().ok_or_else(|| E_FAIL.into())
        }

        fn EnumUIElements(&self) -> Result<IEnumTfUIElements> {
            Err(E_NOTIMPL.into())
        }
    }

    fn list(strings: &[&'static str], selected: u32) -> ITfUIElement {
        List {
            count: Some(strings.len() as u32),
            strings: strings.iter().copied().map(Some).collect(),
            selected: Some(selected),
        }
        .into()
    }

    /// TSFの代わりに、要素の表示、更新、終了を知らせる。
    #[test]
    fn 表示中の候補の一覧を読む() {
        let map = ElementMap::default();
        let elements = Rc::<RefCell<Elements>>::default();
        let sink: ITfUIElementSink = Sink(ThreadBound::new(SinkState {
            manager: Manager(ThreadBound::new(Rc::clone(&map))).into(),
            elements: Rc::clone(&elements),
        }))
        .into();
        let current = || elements.borrow().current().cloned();
        let candidates = |list: &[&str], selected| {
            Some(Candidates::new(
                list.iter().map(|text| (*text).to_owned()).collect(),
                selected,
            ))
        };
        // OSに表示させるかを返す。
        let begin = |id| {
            let mut show = BOOL::from(true);
            // SAFETY: `show`は書き込み可能である。
            unsafe { sink.BeginUIElement(id, &mut show) }.map(|()| show.as_bool())
        };

        // 候補の一覧だけを、OSに表示させない。
        map.borrow_mut().insert(1, Other.into());
        assert_eq!(begin(1), Ok(true));
        assert_eq!(current(), None);
        map.borrow_mut().insert(2, list(&["亜", "阿", "😀"], 1));
        assert_eq!(begin(2), Ok(false));
        assert_eq!(current(), candidates(&["亜", "阿", "😀"], 1));
        // SAFETY: OSに表示させるかを受け取らないときは、NULLを渡せる。
        unsafe { sink.BeginUIElement(2, std::ptr::null_mut()) }.unwrap();
        assert!(begin(9).is_err());

        map.borrow_mut().insert(2, list(&["唖"], 0));
        // SAFETY: 番号を渡すだけである。
        let update = |id| unsafe { sink.UpdateUIElement(id) };
        update(2).unwrap();
        assert_eq!(current(), candidates(&["唖"], 0));
        update(1).unwrap();
        assert!(update(9).is_err());
        assert_eq!(current(), candidates(&["唖"], 0));

        // 取得できない候補は空の文字列に、選んでいる候補が分からなければ0番にする。
        let partly = List {
            count: Some(2),
            strings: vec![None, Some("亜")],
            selected: None,
        };
        map.borrow_mut().insert(3, partly.into());
        assert_eq!(begin(3), Ok(false));
        assert_eq!(current(), candidates(&["", "亜"], 0));
        // 誤った数でも、読み続けない。
        let endless = List {
            count: Some(u32::MAX),
            strings: vec![Some("亜")],
            selected: Some(u32::MAX),
        };
        map.borrow_mut().insert(3, endless.into());
        update(3).unwrap();
        let endless = current().unwrap();
        assert_eq!((endless.list.len(), endless.selected), (0x1_0000, 0));
        let broken = List {
            count: None,
            strings: vec![],
            selected: None,
        };
        map.borrow_mut().insert(3, broken.into());
        update(3).unwrap();
        assert_eq!(current(), candidates(&[], 0));

        // 終わった一覧だけを捨てる。
        // SAFETY: 番号を渡すだけである。
        let end = |id| unsafe { sink.EndUIElement(id) };
        end(3).unwrap();
        assert_eq!(current(), candidates(&["唖"], 0));
        end(2).unwrap();
        assert_eq!(current(), None);
        end(2).unwrap();
    }

    fn candidates(text: &str) -> Candidates {
        Candidates::new(vec![text.to_owned()], 0)
    }

    #[test]
    fn 作ったスレッドだけで値を使う() {
        let value = Rc::new(5);
        let bound = ThreadBound::new(Rc::clone(&value));
        assert_eq!(bound.get(), Some(&value));
        thread::scope(|scope| {
            scope.spawn(|| assert!(bound.get().is_none()));
        });
        drop(bound);
        assert_eq!(Rc::strong_count(&value), 1);

        // ほかのスレッドでは、参照の数を変えない。
        let bound = ThreadBound::new(Rc::clone(&value));
        thread::spawn(|| drop(bound)).join().unwrap();
        assert_eq!(Rc::strong_count(&value), 2);
    }

    #[test]
    fn 最後に表示された候補の一覧を返す() {
        let mut elements = Elements::default();
        assert_eq!(elements.current(), None);
        elements.update(3, candidates("a"));
        elements.update(1, candidates("b"));
        assert_eq!(elements.current(), Some(&candidates("b")));
        // 更新しても、順は変わらない。
        elements.update(3, candidates("c"));
        assert_eq!(elements.current(), Some(&candidates("b")));
        elements.remove(1);
        elements.remove(7);
        assert_eq!(elements.current(), Some(&candidates("c")));
        elements.remove(3);
        assert_eq!(elements.current(), None);
    }
}
