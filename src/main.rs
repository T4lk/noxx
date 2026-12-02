#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gpui_kit::*;

#[allow(dead_code)]
mod system;

struct Noxx;

impl Render for Noxx {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(rgb(0x0c0c0d)).text_color(rgb(0xe2e2e8)).child("noxx")
    }
}

fn main() {
    env_logger::init();
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Noxx)).unwrap();
    });
}
