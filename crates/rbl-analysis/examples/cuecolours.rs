//! Prints rekordbox's cue colour for each palette index (read-only, no I/O).
#![allow(clippy::print_stdout, clippy::pedantic, reason = "a developer tool run by hand")]

fn main() {
    for index in 0u8..=63 {
        let drawn = rbl_anlz::cue_colour_drawn(index);
        let stored = rbl_anlz::cue_colour(index);
        println!("{index}\tdrawn={drawn:?}\tstored={stored:?}");
    }
}
