use dreamvm_liveview::{Assigns, ProjectionBudget};

type Result<T> = std::result::Result<T, &'static str>;
type Vec = ();
struct Ok;
struct Err;
#[allow(unused_macros)]
macro_rules! vec {
    ($($tokens:tt)*) => { compile_error!("caller vec! leaked into derive") };
}

#[derive(Assigns)]
struct Page {
    title: String,
}

fn main() -> Result<()> {
    let _: Vec = ();
    let _ = (Ok, Err);
    let _ = Page { title: String::new() }.fields(&ProjectionBudget::default());
    std::result::Result::Ok(())
}
