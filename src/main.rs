#[cfg(feature = "app")]
mod app;
mod models;
mod player;
mod storage;
#[cfg(feature = "app")]
mod ui;

#[cfg(feature = "app")]
fn main() {
    app::run();
}

#[cfg(not(feature = "app"))]
fn main() {}
