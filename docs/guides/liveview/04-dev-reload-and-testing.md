# Reload and test a view

Change a Rust template while Phoenix is serving the Pulse dashboard, then
check the change at two levels. A Rust test can render one row and catch a
mistyped event name. A Phoenix test can submit the form and observe the
reply from the connected page.

Use the [Pulse example](../../../examples/phoenix-rust-liveview/README.md#run-and-test)
for this chapter. The commands below use the original dashboard at `/`, so
you can run the tests even if you haven't added the notebook route.

## See a Rust edit on a running page

With a release build of the DreamVM CLI on your path, start the example
from the repository root. The first build fetches the Phoenix packages and compiles
the Rust view crate, the library that contains the callbacks.

```sh
cd examples/phoenix-rust-liveview
dreamvm dev
```

Open <http://127.0.0.1:4000/>. Choose **degraded** and inspect the row for
`<edge & auth>`. The angle brackets are part of the service's name, and the
chart beside it has one bar per recent request. Press **Refresh** to ask the
collector for a new measurement round.

In [dashboard_view.rs](../../../examples/phoenix-rust-liveview/native/pulse_views/src/dashboard_view.rs),
change the heading in the Rust template from `Service pulse` to
`Service latency` and save. Leave `dreamvm dev` running. Once the rebuild
finishes, request the page again and look for the new heading.

Phoenix is still serving requests in the same VM. A Rust callback that was
waiting for a service when you saved can finish with the code it started
with, and Phoenix renders that result with its matching template. The first
render using the new code sends all its dynamic values to the client.

Keep the view's registered name unique across loaded crates. A duplicate
name prevents the new registration from loading, so if you still see the
old page, read the rebuild diagnostic in the terminal. Restore the original
heading when you're done experimenting.

## Render HTML with just Rust

Run the existing row test in a second terminal from the example directory.

```sh
cargo test --test views a_row_escapes_the_service_name
```

This check constructs a row from recorded measurements and renders it to a
string without booting Phoenix. It can tell whether a service called
`<edge & auth>` reaches the HTML as text before a browser ever sees it.

Create `native/pulse_views/tests/render_checks.rs` with these tests and run
`cargo test --test render_checks`. The budget passed to `render_html` bounds
the work it can do, just as a view's rendering limits do on the server.

```rust
use dreamvm_liveview::prelude::*;
use pulse_views::components::ServiceRow;
use pulse_views::dashboard_view::PulseDashboard;

#[test]
fn a_sample_has_an_escaped_name_and_a_chart() -> Result<(), ViewError> {
    let row = ServiceRow::new("edge", "<edge & auth>", &[180, 480])?;
    let html = ServiceRow::template()
        .render_html(&row, &ProjectionBudget::default())?;

    assert!(html.contains("&lt;edge &amp; auth&gt;"));
    assert!(html.contains("<title>480 ms</title>"));
    Ok(())
}

#[test]
fn dashboard_controls_name_real_events() {
    PulseDashboard::assert_events_valid();
}
```

`assert_events_valid()` checks the literal `phx-*` event bindings against
the view's event enum. To catch a mismatch on every build, Pulse also
checks its template in a constant expression inside `render`.

```rust
const { TEMPLATE.assert_events_valid::<DashboardEvent>() };
```

Try changing only `phx-change="filter"` to `phx-change="filters"` in the
dashboard template. The build points to the event check because the enum
declares `Filter`. Restore `filter` and run `cargo test --test views` to check
the row identities, latency calculations, and rendered chart together.

## Drive the Phoenix route from a test

`Phoenix.LiveViewTest` is Phoenix's test client for a running LiveView.
It can connect the page, find a form, and submit it without opening a
browser or listening on a port. Use it when the question involves the
router, a connected mount, a flash, or a reply.

Add this test inside the example's existing
[PulseLiveTest module](../../../examples/phoenix-rust-liveview/test/pulse_live_test.exs).
Its setup resets the collector to round one before each test, and its imports
supply `build_conn` (which creates a test HTTP connection) and the LiveView test helpers.

```elixir
test "refresh advances the displayed round and replies to the submit" do
  {:ok, view, _html} = live(build_conn(), "/")
  assert has_element?(view, "#round", "1")

  view |> form("#refresh") |> render_submit()

  assert_reply(view, %{"round" => 2})
  assert has_element?(view, "#round", "2")
end
```

The same form submission has two observable results. The reply acknowledges the
particular request, and the changed text shows that Phoenix applied the new
assigns. If just the acknowledgment breaks, the two assertions tell you
which part of the callback to inspect.

An Erlang helper can exercise the same form from that ExUnit test. Put this in
`src/pulse_probe.erl` in the Mix project. After `live/2` connects, call
`:pulse_probe.refresh(view)` in place of the submit and keep both assertions.

```erlang
-module(pulse_probe).
-export([refresh/1]).

refresh(View) ->
    Test = 'Elixir.Phoenix.LiveViewTest',
    Form = Test:form(View, <<"#refresh">>),
    Test:render_submit(Form).
```

For a disconnected render, the example uses `get(build_conn(), "/")` and
checks the HTTP response before making a socket connection. Its connected
tests also broadcast a sample from another process and use
`assert_push_event` to check the event delivered to the page. A Rust-only
stream template renders an empty stream slot, so use a connected test to
check operations that insert or delete stream rows.

## Run the walkthrough and suites

From the example directory, run the walkthrough defined in `dreamvm.toml`.

```sh
dreamvm run
```

Watch the filter and refresh steps. The first one hides healthy services
using measurements the view already has. The next asks the collector for
new measurements, which brings another service into the degraded list.

```sh
dreamvm test
```

This runs ExUnit, Elixir's test runner, and the crate's Cargo tests. To
follow a particular failure, compare the [Rust render tests](../../../examples/phoenix-rust-liveview/native/pulse_views/tests/views.rs)
with the [Phoenix walkthrough](../../../examples/phoenix-rust-liveview/test/walkthrough_test.exs).
The [SDK reference](../../reference/rust-sdk/liveview.md#callback-contracts)
gives the callback and reload contracts behind those checks.
