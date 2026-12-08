# Render streams, SVG, and components

Update a service's chart when a measurement arrives, or append the measurement
to a scrolling log. The chart needs its recent samples for the next update.
The log can hand each entry to Phoenix as soon as Rust has rendered it.

The [Pulse dashboard](../../../examples/phoenix-rust-liveview/native/pulse_views/src/dashboard_view.rs)
keeps the samples in its assigns, the state Phoenix gives back to Rust on
each callback. If you already use Phoenix's `stream_insert`, skip down to
[the activity log](#append-to-an-activity-log) for the corresponding Rust call.

## Keep the rows you need to read

Use `KeyedRows<ServiceRow>` when a visitor can filter a list or when updating
one row depends on its previous value. Each key identifies the same service
as rows move on screen. Here the collection uses each service's ID as its key.

```rust
use dreamvm_liveview::prelude::*;
use pulse_views::components::ServiceRow;

fn fleet() -> Result<KeyedRows<ServiceRow>, ViewError> {
    let edge = ServiceRow::new("edge", "<edge & auth>", &[180, 480])?;
    let search = ServiceRow::new("search", "search", &[45, 60])?;
    KeyedRows::new(vec![("edge".into(), edge), ("search".into(), search)])
}
```

This function can live in a Rust test that imports the Pulse library.
`"edge".into()` converts the service ID to a `RowKey`, just as
`RowKey::from(service)` does in the lookup below.
`KeyedRows::new` checks for duplicate keys. Once the list exists, you
can change the values and preserve the identities Phoenix uses for updates.

```rust
fn sample(rows: &mut KeyedRows<ServiceRow>, service: &str, ms: i64) -> Result<(), ViewError> {
    if let Some(row) = rows.get_mut(&RowKey::from(service)) {
        *row = row.with_sample(ms)?;
    }
    Ok(())
}
```

Use `iter_mut()` for an ordered sequence of `(&RowKey, &mut ServiceRow)`
pairs, for example when matching rows to a batch of samples by key.
Use `iter_values_mut()` when the values alone are enough. Pulse uses it to
find a row by its service ID, update its latency history, and rebuild the
filtered list from the full fleet.

## Give a row its own template

A Rust component pairs an assigns struct with a reusable template by
implementing `ComponentAssigns`. A parent can place one in a
`Component<A>` field, use `Option<Component<A>>` for an optional child,
or render a whole `KeyedRows<A>` collection through one slot.

In Pulse, an HTML table row owns the outer `<svg>` element. Its `{@bars}`
slot sits inside that element, so each child is an SVG fragment. This
smaller bar component needs only a height and an accessible label.

```rust
#[derive(Assigns)]
struct Bar {
    height: SvgNumber,
    label: String,
}

impl ComponentAssigns for Bar {
    fn template() -> &'static Template<Self> {
        heex_svg!(Self, r#"<rect width="8" height={@height}><title>{@label}</title></rect>"#)
    }
}
```

Build the height with `SvgNumber::new`, which accepts finite numbers.
`heex_svg!` checks the fragment in SVG context, while `heex!` checks an
HTML root and recognizes the switch to SVG inside `<svg>`. Pulse's
[component definitions](../../../examples/phoenix-rust-liveview/native/pulse_views/src/components.rs)
show the row, the chart's coordinate system, and the position of each bar.

## Append to an activity log

A Phoenix LiveView stream is a collection updated by sending inserts and
deletes to the browser. The SDK's stream type is `LiveStream<T>`. Phoenix
prunes the pending entries after rendering, so a long-lived log doesn't
have to keep yesterday's entries in the page assigns.

```rust
#[derive(Assigns)]
struct Entry {
    body: String,
}

impl StreamRow for Entry {
    const TEMPLATE: &'static Template<Self> =
        heex!(Self, "<li id={@stream_dom_id}>{@body}</li>");
}

#[derive(Assigns)]
struct Log {
    entries: LiveStream<Entry>,
}

const LOG: &Template<Log> =
    heex!(Log, r#"<ol id="activity" phx-update="stream">{@entries}</ol>"#);
```

Use `LOG` as the view's template. The container's `phx-update="stream"`
tells Phoenix's browser JavaScript to insert and delete individual rows
without replacing the list. Give the container a static ID and put the stream
slot directly inside it. Each row has a single root whose `id={@stream_dom_id}`
takes its value from the insert operation.

Initialize the stream in a synchronous `mount` using `ctx.view_ready(page)`.
`LiveStream::new()` marks the field, and `stream(...)` defines `:entries` in
Phoenix before the first render. Pass an empty iterator of `(dom_id, Entry)`
pairs for an empty log, or supply your initial rows.

```rust
fn mount(_: (), ctx: &MountCtx<'_>) -> Result<ViewReady<Log>, ViewError> {
    let page = Log { entries: LiveStream::new() };
    ctx.view_ready(page).stream(
        Log::ENTRIES,
        std::iter::empty::<(&str, Entry)>(),
        StreamInsert::default(),
    )
}
```

An async callback receives a `ViewCtx`. Pass it to this helper, which uses
`ctx.ready(page)` to append a sample.

```rust
fn append_sample(
    page: Log, ctx: &ViewCtx<'_>, id: u64, body: String,
) -> Result<ViewReady<Log>, ViewError> {
    ctx.ready(page).stream_insert(
        Log::ENTRIES,
        format!("activity-{id}"),
        Entry { body },
        StreamInsert::append().with_limit(-100),
    )
}
```

Call this helper with a stable sample ID. The negative limit keeps the last
100 entries as new ones arrive at the end. `Log::ENTRIES` is the stream key
generated from the field name. Use it with `stream` to queue a batch, or with
`stream_delete_by_dom_id` and the same server-generated ID to remove one row.

## Render a note as text or formatted HTML

`heex!` accepts a checked subset of HTML5. Dynamic text gets escaped and a
dynamic attribute occupies the whole value, as in `class={@classes}`.
Use `ClassList` for separate class tokens and `SafeFragment` for formatted
content built from text, emphasis, links with checked destinations, and lists.

```rust
#[derive(Assigns)]
struct Editor {
    classes: ClassList,
    summary: SafeFragment,
    body: String,
}

fn editor(body: &str) -> Result<Editor, ViewError> {
    Ok(Editor {
        classes: ClassList::new(["note", "editing"])?,
        summary: SafeFragment::emphasis(body)?,
        body: body.into(),
    })
}

const EDITOR: &Template<Editor> = heex!(Editor,
    "<section class={@classes}><p>{@summary}</p><textarea>{@body}</textarea></section>");
```

Give the editor a note containing `</textarea>`. The emphasis renders as an
`<em>` element around escaped text, and the text area displays the literal
closing tag. Its body is RCDATA, the HTML context where character references
decode to text. A dynamic scalar fills the entire body, and the renderer
preserves a leading newline when the browser parses it.

## Set a per-view limit

Set `LiveView::limits()` by adding a method to the annotated view impl.
This one caps the rows that can be admitted to a collection.

```rust
fn limits() -> Limits {
    Limits { rows: 128, ..Limits::default() }
}
```

The host caps each limit at its default. Child components share the parent's
render budget, so a nested chart doesn't get a fresh allowance. A limit
failure returns a `ViewError` before the result is published. To exercise
the same bounds in a [Rust render test](04-dev-reload-and-testing.md),
pass `ProjectionBudget::new(YourView::limits())` to `render_html`.
