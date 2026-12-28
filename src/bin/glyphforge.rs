//! Native desktop entry point for **GlyphForge** (*Craft type. Shape identity.*).
//!
//! Run with:
//! - `cargo run --bin glyphforge` (GPU `wgpu` compositor with automatic `softbuffer` fallback)
//! - `MIN_BACKEND=soft cargo run --bin glyphforge` (force CPU software compositor)

fn main() {
    glyphforge::desktop::run_desktop();
}
