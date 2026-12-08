# Phoenix LiveView in Rust

Mount a Rust page in a Phoenix app, accept a form submission, and update
the browser when a service sends a measurement. Phoenix handles the URL,
socket, and browser updates while Rust checks the types of the page state,
events, and templates.

## Run the dashboard

With a release build of the DreamVM CLI on your path, start the example
from the repository root. The [Pulse setup instructions](../../../examples/phoenix-rust-liveview/README.md#run-and-test)
cover the tools and the first dependency build.

```sh
cd examples/phoenix-rust-liveview
dreamvm dev
```

Open <http://127.0.0.1:4000/>, select **degraded**, then press **Refresh**.
The filter first narrows the rows that Rust already has. Refresh asks the
collector for a new round, so another service can cross the latency threshold
while you're looking at the same page.

## Build a view

| Chapter | What you'll do |
| --- | --- |
| [1. Mount your first Rust LiveView](01-first-rust-liveview.md) | Add a page to the Phoenix router and see the HTTP and socket mounts. |
| [2. Handle forms, messages, and URLs](02-events-forms-flash-and-urls.md) | Decode a nested form, reply to its sender, and listen for service updates. |
| [3. Render streams, SVG, and components](03-streams-svg-and-components.md) | Update keyed rows, append a stream item, and draw a chart with checked markup. |
| [4. Reload and test a view](04-dev-reload-and-testing.md) | Change a running Rust view and test its HTML and connected behavior. |

If you're coming from Elixir, start at [the router in chapter 1](01-first-rust-liveview.md#bind-the-name-to-a-url)
to see where an ordinary LiveView module calls Rust. If you're coming from
Rust, the same chapter starts with the library and shows where Phoenix keeps
its state.
Keep the [Rust SDK reference](../../reference/rust-sdk/liveview.md) handy for
the exact callback contracts and allowed template elements.
