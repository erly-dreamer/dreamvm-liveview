use dreamvm_liveview::heex;

struct Page {
    optional: Option<String>,
    list: Vec<String>,
}

fn main() {
    let _ = heex!(Page, "<p>{@optional}</p>");
    let _ = heex!(Page, "<p>{@list}</p>");
}
