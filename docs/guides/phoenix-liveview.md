# Phoenix and LiveView on DREAM

Use the [Phoenix LiveView in Rust book](liveview/README.md) to mount a Rust
page in a Phoenix app and follow a browser event back to its Rust callback.
The [Pulse dashboard](../../examples/phoenix-rust-liveview/README.md) puts the
same pieces together in a runnable service monitor.

<a id="write-a-typed-liveview-in-rust"></a>

- [Mount a typed LiveView and wire its Phoenix route](liveview/01-first-rust-liveview.md)

<a id="call-services-and-subscribe-to-pubsub"></a>
<a id="what-phoenix-sees"></a>

- [Handle forms, flash, navigation, and PubSub messages](liveview/02-events-forms-flash-and-urls.md)

<a id="compose-typed-html-and-svg-components"></a>

- [Render streams and compose HTML and SVG components](liveview/03-streams-svg-and-components.md)

<a id="run-live-reload-and-deploy"></a>

- [Reload Rust code and test the running view](liveview/04-dev-reload-and-testing.md)

<a id="related-reading"></a>

See the [SDK reference](../reference/rust-sdk/liveview.md) for callback
contracts and the [deployment reference](https://github.com/erly-dreamer/dreamvm/blob/main/docs/reference/operations/deployment.md)
for packaging a Phoenix application.
