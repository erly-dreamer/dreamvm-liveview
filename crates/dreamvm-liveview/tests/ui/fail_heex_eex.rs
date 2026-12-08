use dreamvm_liveview::{heex, heex_svg};

struct Page;

fn main() {
    let _ = heex!(Page, "<p><%= @title %></p>");
    let _ = heex_svg!(Page, "<g><% if ready %></g>");
}
