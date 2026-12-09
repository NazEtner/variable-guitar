//! エフェクト（docs/DESIGN.md §14）。
//!
//! ```text
//! DI → Compressor → Overdrive → [アンプ] → キャビネット（ここからステレオ）→ Chorus → Delay → Reverb
//! ```
//! どれも Off なら素通り。

pub mod chorus;
pub mod comp;
pub mod delay;
pub mod overdrive;
pub mod reverb;
