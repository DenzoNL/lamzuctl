//! `--gallery`: every component in every state (SPEC §12), for review.

use gpui_kit::{Context, IntoElement, ParentElement, Render, Styled, Window, div};

pub struct Gallery;

impl Gallery {
    pub fn new(_window: &mut Window, _cx: &mut Context<'_, Self>) -> Self {
        Self
    }
}

impl Render for Gallery {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<'_, Self>) -> impl IntoElement {
        div().size_full().child("gallery")
    }
}
