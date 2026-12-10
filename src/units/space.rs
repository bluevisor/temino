//! Positions in three spaces, each its own type, so a mouse position
//! can't be used as a layout one without its zoom, nor a layout one drawn
//! without its scale:
//!
//! - `Points`: the window's logical points, as the platform reports the
//!   mouse and the window's size and takes back the input method's caret
//!   and native views' frames.
//! - `Layout`: what the UI is laid out and drawn in (every `Rect`): window
//!   points divided by the zoom (⌘+ makes a smaller layout drawn larger).
//! - `Pixels`: the physical pixels of the frame.
//!
//! Going from one to another is only `Scale::to`, with the scale between
//! them.

use std::marker::PhantomData;

/// The window's logical points (unzoomed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Points {}
/// Zoomed points: what the UI is laid out in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layout {}
/// Physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pixels {}

/// A position (or a size: an offset from the origin) in space `U`.
#[derive(Debug)]
pub struct Point<U> {
    pub x: f32,
    pub y: f32,
    unit: PhantomData<U>,
}

impl<U> Point<U> {
    pub const fn new(x: f32, y: f32) -> Point<U> {
        Point { x, y, unit: PhantomData }
    }
}

// Derives would ask the same of `U`, which is never made.
impl<U> Clone for Point<U> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<U> Copy for Point<U> {}
impl<U> PartialEq for Point<U> {
    fn eq(&self, other: &Self) -> bool {
        (self.x, self.y) == (other.x, other.y)
    }
}

/// How many `To` units one `From` unit is: `mul / div` (kept apart so
/// dividing by the zoom stays an exact division).
#[derive(Debug)]
pub struct Scale<From, To> {
    mul: f32,
    div: f32,
    unit: PhantomData<(From, To)>,
}

impl<From, To> Clone for Scale<From, To> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<From, To> Copy for Scale<From, To> {}
impl<From, To> PartialEq for Scale<From, To> {
    fn eq(&self, other: &Self) -> bool {
        self.factor() == other.factor()
    }
}

impl<From, To> Scale<From, To> {
    pub const fn new(factor: f32) -> Scale<From, To> {
        Scale { mul: factor, div: 1.0, unit: PhantomData }
    }

    pub fn factor(self) -> f32 {
        self.mul / self.div
    }

    /// `point` in the other space: the one conversion between spaces.
    pub fn to(self, point: Point<From>) -> Point<To> {
        Point::new(self.length(point.x), self.length(point.y))
    }

    /// One length (a width, a height, one coordinate) in the other space.
    pub fn length(self, length: f32) -> f32 {
        if self.div == 1.0 {
            length * self.mul
        } else {
            length * self.mul / self.div
        }
    }

    /// The way back.
    pub fn inverse(self) -> Scale<To, From> {
        Scale { mul: self.div, div: self.mul, unit: PhantomData }
    }
}

impl Scale<Layout, Pixels> {
    /// The length nearest `v` that is a whole number of physical pixels.
    pub fn snap(self, v: f32) -> f32 {
        let s = self.factor();
        (v * s).round() / s
    }

    /// The point nearest `point` that sits on a whole physical pixel.
    pub fn snap_point(self, point: Point<Layout>) -> Point<Layout> {
        Point::new(self.snap(point.x), self.snap(point.y))
    }
}

impl Scale<Points, Layout> {
    /// Window points to layout at `zoom` (layout is window points / zoom).
    pub fn unzoom(zoom: f32) -> Scale<Points, Layout> {
        Scale { mul: 1.0, div: zoom, unit: PhantomData }
    }
}
