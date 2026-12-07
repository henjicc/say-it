//! 原生悬浮窗共用层：画什么、何时画、如何响应输入。不依赖任何平台 API。
pub mod anim;
pub mod answer;
pub mod assistant_dock;
pub mod blur;
pub mod canvas;
pub mod geom;
pub mod ime_candidate;
pub mod indicator;
pub mod look;
pub mod markdown;
pub mod orb;
pub mod orb_menu;
pub mod present;
pub mod recorder;
pub mod screen;
pub mod spec;
pub mod subtitle;
pub mod svg;
#[cfg(test)]
mod testing;
pub mod ui;
pub mod window;
