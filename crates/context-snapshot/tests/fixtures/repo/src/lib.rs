pub const LIMIT: usize = 8;

pub static GLOBAL: &str = "ready";

pub struct Widget;

impl Widget {
    pub fn value(&self) -> usize {
        LIMIT
    }

    pub const NAME: &str = "widget";
}

pub fn top_level(input: usize) -> usize {
    input + LIMIT
}

announce!("module statement");
