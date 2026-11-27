//! 터미널 뷰어의 구성 요소를 공개한다. 바이너리와 통합 테스트가 동일한 코드를 호출한다.

pub mod app;
mod clipboard;
pub mod config;
pub mod format;
pub mod highlight;
pub mod input;
pub mod parser;
pub mod ssh_tail;
pub mod tail;
pub mod ui;
