#![windows_subsystem = "windows"]
mod archive;
mod history;
mod integration;
mod media_compare;
mod model;
mod shell;
mod space;
mod storage;
mod ui;
mod video_decode;

fn main() {
    integration::main_entry();
}
