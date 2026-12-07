//! 原生输入法候选条的离线渲染快照场景：覆盖亮/暗双主题、96/144 DPI、长候选词裁剪、
//! 屏幕热词与 AI 重排微标、灰字 Tab 续写预览以及屏幕边缘防溢出定位。

use super::{Driver, Session, Snapshots};
use crate::desktop::native_win::candidate::snapshot_driver::{
    self as driver, AiHintState, CandidateBadge, CandidateCommand, CandidateItem,
    ImeCandidateViewModel,
};
use sayit_overlay_core::geom::PxRect;
use sayit_overlay_core::look::{Look, Theme, Tone};

const DRIVER: Driver = Driver {
    create_window: driver::create_window,
    frame_timer: driver::FRAME_TIMER,
    frame_timer_active: driver::frame_timer_active,
    capture: driver::capture,
};

const WORK: PxRect = PxRect::new(0, 0, 1920, 1040);
const CARET_MID: PxRect = PxRect::new(320, 420, 2, 24);
const CARET_BOTTOM_RIGHT: PxRect = PxRect::new(1860, 1005, 2, 24);

#[test]
fn native_snapshot_ime_candidate() {
    let mut snaps = Snapshots::new("ime-candidate");
    for dpi in [96, 144] {
        scenes(&mut snaps, dpi);
    }
    snaps.finish();
}

fn rich_view() -> ImeCandidateViewModel {
    ImeCandidateViewModel {
        preedit: "shuo'ba".into(),
        cursor: 7,
        candidates: vec![
            CandidateItem {
                label: "1".into(),
                text: "说吧".into(),
                comment: String::new(),
                badge: CandidateBadge::ScreenHotword,
            },
            CandidateItem {
                label: "2".into(),
                text: "说话".into(),
                comment: String::new(),
                badge: CandidateBadge::AiReranked,
            },
            CandidateItem {
                label: "3".into(),
                text: "硕霸".into(),
                comment: String::new(),
                badge: CandidateBadge::None,
            },
            CandidateItem {
                label: "4".into(),
                text: "说白了".into(),
                comment: String::new(),
                badge: CandidateBadge::None,
            },
            CandidateItem {
                label: "5".into(),
                text: "说罢".into(),
                comment: String::new(),
                badge: CandidateBadge::None,
            },
        ],
        highlighted: 0,
        page: 0,
        has_prev_page: false,
        has_next_page: true,
        ascii_mode: false,
        ai_hint: AiHintState::CompletionPreview {
            ghost_text: "内置输入法真顺手".into(),
        },
    }
}

fn long_candidates_view() -> ImeCandidateViewModel {
    ImeCandidateViewModel {
        preedit: "zhong'hua'ren'min'gong'he'guo".into(),
        cursor: 29,
        candidates: vec![
            CandidateItem {
                label: "1".into(),
                text: "中华人民共和国万岁万岁万万岁".into(),
                comment: String::new(),
                badge: CandidateBadge::AiReranked,
            },
            CandidateItem {
                label: "2".into(),
                text: "中华人民".into(),
                comment: String::new(),
                badge: CandidateBadge::None,
            },
            CandidateItem {
                label: "3".into(),
                text: "中华".into(),
                comment: String::new(),
                badge: CandidateBadge::None,
            },
        ],
        highlighted: 0,
        page: 1,
        has_prev_page: true,
        has_next_page: false,
        ascii_mode: false,
        ai_hint: AiHintState::CorrectionPending,
    }
}

fn show_scene<'a>(
    snaps: &'a mut Snapshots,
    dpi: u32,
    tone: Tone,
    view: ImeCandidateViewModel,
    caret: PxRect,
) -> Session<'a> {
    let s = snaps.session(DRIVER, dpi);
    let look = Look {
        theme: Theme {
            tone,
            ..Theme::DEFAULT
        },
        ..Look::WINDOWS_LEGACY
    };
    driver::set_look(s.hwnd(), look);
    driver::apply(
        s.hwnd(),
        CandidateCommand::Show {
            view,
            caret,
            work: WORK,
            monitor_dpi: Some(dpi),
        },
    );
    s
}

fn scenes(snaps: &mut Snapshots, dpi: u32) {
    show_scene(snaps, dpi, Tone::Light, rich_view(), CARET_MID).shot("light-badges-ghost");
    show_scene(snaps, dpi, Tone::Dark, rich_view(), CARET_MID).shot("dark-badges-ghost");
    {
        let mut s = show_scene(snaps, dpi, Tone::Light, long_candidates_view(), CARET_BOTTOM_RIGHT);
        s.mouse_move((48.0, 48.0));
        s.shot("light-long-bottom-right-edge");
    }
}
