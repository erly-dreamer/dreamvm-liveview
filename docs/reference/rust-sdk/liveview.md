# Phoenix LiveView Rust SDK reference

`dreamvm-liveview` lets Rust callbacks run directly on Phoenix's LiveView
channel process. Phoenix retains the socket, assigns, change tracking,
comprehension diffing, navigation, and transport; Rust handles bounded
projection, typed callbacks, and contextual template rendering.

For a task-oriented walkthrough, read the
[Phoenix and LiveView guide](../../guides/phoenix-liveview.md) and inspect the
runnable [Phoenix and Rust LiveView example](../../../examples/phoenix-rust-liveview/).

## Framework compatibility

The [Phoenix and Rust LiveView example](../../../examples/phoenix-rust-liveview/)
runs **Phoenix 1.8.17** and **Phoenix LiveView 1.1.34**; start new applications
from those patched releases. The shipped companion adapter
(`dreamvm_liveview::adapter::{ADAPTER_EX, LIVEVIEW_BEAM, ADAPTER_BEAM}`,
modules `Elixir.DreamVM.LiveView` and `Elixir.DreamVM.LiveView.Adapter`)
targets the LiveView 1.1 protocol for `Rendered` and `Comprehension` closures,
change tracking, and navigation. Define view modules with
`use DreamVM.LiveView, view: "my_view"` so multiple Rust and Elixir LiveViews
share a single `live_session`; mounting `DreamVM.LiveView.Adapter` directly
with `session: %{"dreamvm_view" => "my_view"}` remains supported.

The [LiveView parity suite](../../../acceptance/liveview_parity/README.md)
compares the adapter's wire output and browser behavior with stock Phoenix on a
closed Phoenix 1.8.9 and LiveView 1.1.30 graph. That graph is a test fixture,
not a recommended application pin: `mix deps.get` reports it as having known
vulnerabilities. Applications pinning a different Phoenix or LiveView graph
should qualify their locked graph against their target browser and transport
behavior.

`just liveview-flash-parity` and `just liveview-stream-parity` check the
adapter's flash and stream behavior on LiveView 1.1.30 and 1.2.14.

## Default phase admission budgets

Every projection and render phase is bounded by `dreamvm_liveview::Limits`
(enforced through `ProjectionBudget`). Checked arithmetic rejects overflow, and
A ceiling failure returns a `ViewError` with kind
`ViewErrorKind::LimitExceeded` before allocation or publication. Dispatch
reports bounded field, event, or limit details when available. Budget and
allocation refusals raise `system_limit`. Malformed wire arguments, invalid
fields, and unrecognized views or client events raise `badarg`.
Unknown server-message tags are ignored.

Override `LiveView::limits()` to lower the defaults below. The same ceilings
apply to input projection, output publication, template rendering, and
stream operations. Build results with `ctx.ready(assigns)` in async callbacks
or `ctx.view_ready(assigns)` in mount and params callbacks to apply the view's
limits while staging effects. Standalone builders use the host defaults
unless constructed with `with_limits`.

| Limit field | Default value | Scope and accounting |
| --- | --- | --- |
| `depth` | `16` | Logical container nesting (maps/records, tuples, and lists). Proper list tails do not increase depth; `Component<A>` and `Option<T>` wrappers add no extra level. |
| `nodes` | `65_536` | Aggregate scalars, containers, list cells, keys, and prepared descriptor roles visited or built. |
| `rows` | `1_024` | Maximum rows admitted by a `KeyedRows<A>` collection (`KeyedRows::new` and scoped `KeyedRows` decode both cap at `1_024` rows, or a lower phase `rows` limit). |
| `binary_bytes` | `65_536` (`64 KiB`) | Largest visible whole-byte binary admitted before copying (and the byte ceiling for `InternalRoute`). |
| `bytes` | `1_048_576` (`1 MiB`) | Aggregate copied, escaped, and encoded bytes per phase. |
| `lookup_pairs` | `4_096` | Maximum candidate key/value cohort admitted by a single map lookup (`MAX_MAP_PAIRS`). |
| `candidate_pairs` | `262_144` | Aggregate admitted map candidate cohorts across all lookups in a phase (`MapLookupBudget`). |

Phase reset rules:

- Each linked callback receives one fresh `ProjectionBudget` for its complete
  input phase and one fresh budget for its complete output phase.
- `render_dynamics` runs under a single shared `ProjectionBudget` covering all
  changed root slots, nested `Component<A>` / `Option<Component<A>>` subtrees,
  `KeyedRows<A>` snapshots, escaping, and prepared output together. Nested
  fields and child components never reset or bypass the enclosing phase budget.
- `MountCtx::budget` is the input ledger of `mount` and `handle_params`.
  `ViewCtx::budget` is a fresh ledger for values an async callback builds; it
  does not reset when the callback awaits.

## Contextual `heex!` and `heex_svg!` template grammar

Templates are compiled by `heex!(Assigns, "...")` (HTML outer context,
`ContentContext::Html`) and `heex_svg!(Assigns, "...")` (SVG fragment outer
context, `ContentContext::Svg`). Both macros parse static markup at compile
time, reject unsupported constructs during macro expansion, and produce a
`&'static Template<Assigns>`.

### Dynamic slot rules

- Every dynamic slot must have the exact form `{@field}` naming a field on the
  declared `Assigns` struct.
- Braces are reserved in ordinary text: `{` begins a `{@field}` slot and a
  bare `}` is rejected at expansion time. Literal brace text is accepted only
  inside the `<!-- text -->` comment subset and raw-text element bodies
  (`<textarea>`), or spelled in ordinary text with HTML character references
  (`&#123;` for `{`, `&#125;` for `}`). Quoted and unquoted attribute values
  reject braces either way, because a dynamic attribute must occupy the
  complete value.
- Templates contain static markup and `{@field}` slots; branching, loops, and
  formatting run in Rust methods that populate `Assigns` fields
  (`Option<Component<A>>`, `KeyedRows<A>`, and typed attribute values), and all
  dynamic text is contextually escaped.
- `phx-*` event names (`phx-click`, `phx-change`, `phx-submit`, and other
  event bindings) must be static string literals in templates (`phx-click={@event}`
  is rejected at compile time; only `phx-value-*` payload attributes accept
  dynamic `{@field}` values), while Rust branches choose which markup or
  `Component<A>` variant to render.
- Dynamic attributes must occupy the entire unquoted attribute value
  (`attr={@field}`), never a quoted interpolation such as `class="{@field}"`.
- `LiveView::template()` roots must have `ContentContext::Html`. Inserting a
  `Component<A>` or `KeyedRows<A>` whose compiled outer context does not match
  its parent slot returns `ViewErrorKind::InvalidContext` before publication.
- SVG `<title>` and `<desc>` elements have `TextOnly` content context: they
  accept escaped scalars (`String`, signed/unsigned integers, finite `f64`,
  `bool`) and reject all structural children (including empty `KeyedRows`) with
  `ViewErrorKind::InvalidContext`.

### Dynamic attribute and content allowlists

| Position / attribute context | Allowed Rust type and encoding |
| --- | --- |
| Text content (HTML text, SVG `<text>`, `<tspan>`, `<title>`, `<desc>`, and HTML `<textarea>`) | Escaped strings, integers, finite floats, and booleans. Ordinary HTML or SVG content can also contain matching `Component<A>` and `KeyedRows<A>` values. `<title>`, `<desc>`, and `<textarea>` slots take scalar text. |
| Escaped double-quoted text attributes | `AttributeText` supports scalars, `ClassList`, and custom field types. Includes `id`, `class`, `title`, `name`, `value`, `aria-*`, `data-*`, `phx-value-*`, and the HTML attributes listed below. |
| HTML `target` on links and forms, and `type` on inputs | `Target` and `InputType` select supported values. |
| SVG `<use>` and gradient references | `SvgFragment` accepts a local `#identifier`. |
| HTML fragment content | `SafeFragment` composes escaped text, emphasis, links with a typed `Href`, and ordered or unordered lists. |
| HTML presence boolean attributes (HTML context only; 25 attributes) | `bool`. `true` emits the presence attribute (` disabled`); `false` emits an empty binary. |
| Checked routes: `action` | `InternalRoute`, HTML-escaped in double quotes. |
| Checked routes: `href` | Any `AttributeHref`: `InternalRoute`, `ExternalUrl`, or `Href` (internal path, `#`/`?` fragment, or external `http(s)://` URL), HTML-escaped in double quotes. |
| `<time datetime>` | `String` (text attribute, HTML context only). Rejected on all other elements. |
| SVG numeric geometry attributes (SVG context only): `x`, `y`, `x1`, `y1`, `x2`, `y2`, `width`, `height`, `cx`, `cy`, `r`, `rx`, `ry` | Any `AttributeNumber` (`SvgNumber`, signed/unsigned integers, or finite `f64`; rejects `NaN` and infinities). |
| SVG `viewBox` (SVG context only) | `ViewBox { x, y, width, height }` (four finite `SvgNumber` values). |
| SVG `transform` (SVG context only) | `Translate { x, y }` (emits `translate(x y)` only; no arbitrary transform strings). |
| SVG `<path d>` (SVG context only) | `SvgPath` (bounded SVG 1.1 path-data grammar, max 65 536 bytes; validates commands, argument counts, finite floats, nonneg arc radii; empty `""` disables drawing). `SvgPath::parse_strict` returns `SvgPathError` with byte offset. |

Escaped HTML text attributes also include `placeholder`, `alt`, `for`, `role`,
`tabindex`, `min`, `max`, `step`, `pattern`, `autocomplete`, `inputmode`,
`rows`, `cols`, `colspan`, `rowspan`, `rel`, `lang`, `dir`, `phx-debounce`,
`phx-throttle`, `phx-target`, and `phx-update`. A stream container declares
`phx-update="stream"` statically.

A textarea slot occupies the full body, as in
`<textarea>{@body}</textarea>`. Its escaped text preserves a leading newline
when the browser parses the initial HTML or applies a patch.

Each dynamic attribute type also accepts `Option<T>`: `Some(value)` renders
normally, `None` omits the entire attribute (emitting an empty binary in the
dynamic slot). For `Option<bool>` on a presence attribute like `disabled`,
`Some(false)` also omits the attribute (identical to `None`), while
`Some(true)` emits the presence form. For `Option<bool>` on a text attribute
like `aria-expanded`, `Some(false)` emits `aria-expanded="false"` and `None`
omits.

Complete list of the 25 allowlisted HTML presence boolean attributes (rejected
in SVG context):

`disabled`, `checked`, `selected`, `required`, `multiple`, `readonly`,
`autofocus`, `hidden`, `open`, `reversed`, `novalidate`, `formnovalidate`,
`allowfullscreen`, `async`, `autoplay`, `controls`, `default`, `defer`,
`inert`, `ismap`, `itemscope`, `loop`, `muted`, `nomodule`, `playsinline`.

### Static URL validation

Static `href` and `action` attribute values are validated at compile time after
HTML entity decoding. `action` requires a rooted internal path (`/...`).
`href` additionally accepts `http://` and `https://` URLs with a valid
authority, `#fragment`, and `?query` forms. Both reject `javascript:`, `data:`,
protocol-relative `//`, and other unsafe schemes. This catches entity-encoded
XSS vectors like `&#106;avascript:alert(1)` at expansion time.

### LiveStream fields

A `LiveStream<Row>` field declares a Phoenix-owned stream collection.
`#[derive(Assigns)]` generates a `StreamKey<Row>` constant for that field,
such as `Chat::MESSAGES`. Pass the key to `ViewReady::stream`,
`stream_reset`, `stream_insert`, `stream_clear`, or
`stream_delete_by_dom_id`, or to the same methods on `ViewEffects`.
Phoenix applies the operations and prunes pending rows after each render.

Each `LiveStream<Row>` field occupies a content slot in `heex!`. The field
name becomes the stream name in `@streams`. The template validates at
compile time that the stream slot's immediate parent has a non-empty static `id` and
`phx-update="stream"`, and that no stream field is placed more than once.
The row type implements `StreamRow` with a `heex!` template containing
one direct root element with `id={@stream_dom_id}`. The adapter escapes and
inserts the operation's DOM ID in that slot. Row assigns provide the other
template fields.

`StreamInsert` controls row placement: `StreamInsert::append()` (default,
`at: -1`), `prepend()` (`at: 0`), `.with_limit(n)` (cap the collection),
and `.update_only()` (skip if the DOM ID is not already present).
`stream_reset` replaces the entire collection; `stream_clear` removes all
rows without inserting any.

For deletion, derive the stream-scoped DOM ID from an application key on
the server. Empty IDs, IDs longer than 65,536 bytes, and IDs containing
Unicode whitespace or control characters return `ViewErrorKind::InvalidField`.

| Container | Rows owned by | Rust access | Use when |
|---|---|---|---|
| `KeyedRows<R>` | Rust assigns | `get`, `iter`, `get_mut` | The view inspects or sorts rows |
| `LiveStream<R>` | Phoenix socket | None (pending ops only) | Large or append-only lists |

### Reserved assign field names

`#[derive(Assigns)]` rejects the field names `flash`, `live_action`, and
`streams` with diagnostics pointing to their typed alternatives
(`ctx.put_flash(...)`, `ctx.live_action()`, and `LiveStream<Row>`
respectively), since Phoenix owns those socket assigns.

### Allowed and disallowed elements

- **HTML element allowlist:** standard document-body structural, text, form,
  table, list, and media elements (`main`, `section`, `article`, `aside`,
  `header`, `footer`, `nav`, `div`, `span`, `p`, `a`, `button`, `input`,
  `label`, `form`, `select`, `option`, `optgroup`, `textarea`, `fieldset`,
  `legend`, `datalist`, `output`, `progress`, `meter`, `table`, `caption`,
  `colgroup`, `col`, `thead`, `tbody`, `tfoot`, `tr`, `th`, `td`, `ul`, `ol`,
  `li`, `dl`, `dt`, `dd`, `pre`, `code`, `blockquote`, `h1`..`h6`, `strong`,
  `em`, `b`, `i`, `u`, `s`, `small`, `sub`, `sup`, `mark`, `abbr`, `cite`, `q`,
  `samp`, `kbd`, `var`, `time`, `address`, `details`, `summary`, `dialog`,
  `hr`, `br`, `wbr`, `img`, `figure`, `figcaption`, `canvas`, `video`,
  `audio`, `picture`, `source`, `ins`, `del`, `dfn`, `data`, `search`,
  `bdi`, and `bdo`). An `<svg>` element switches its descendants to SVG
  context.
- **SVG element allowlist:** `svg`, `a`, `g`, `path`, `line`, `polyline`,
  `polygon`, `rect`, `circle`, `ellipse`, `text`, `tspan`, `title`, `desc`,
  `defs`, `marker`, `clipPath`, `mask`, `use`, `symbol`, `linearGradient`,
  `radialGradient`, and `stop`. The grammar checks each attribute against its
  element. Paint and mask references use local `url(#identifier)` values.
- **Disallowed elements and constructs:** `script`, `style`, `xmp`, `iframe`,
  `noembed`, `noframes`, `plaintext`, `noscript`, `math`, `foreignObject`,
  document roots (`html`, `head`, `body`), HTML `<title>`, unknown or custom
  elements, dynamic `style` / `srcdoc` / `on*` / arbitrary URL attributes,
  self-closing non-void HTML elements (such as `<div/>`), markup declarations
  (`<!...>`), processing instructions (`<?...>`), and comments outside the
  well-formed `<!-- text -->` subset (leading `>` or `-`, nested `--`, or
  `{@` slots inside comments are rejected). Alpine `x-*` attributes and
  dynamic `phx-hook` are outside the template grammar.

## `InternalRoute` validation matrix

`InternalRoute` represents a checked same-origin absolute path for `href`,
`action`, `push_patch`, and `push_navigate`. It is a navigation syntax check,
never an authorization capability.

| Input component or syntax | Policy |
| --- | --- |
| Prefix and length | Must start with a single `/` and be at most `65,536` bytes. Network-path (`//...`), scheme/authority (`https://...`, `javascript:...`), and relative paths are rejected with `ViewErrorKind::InvalidRoute`. |
| Path (before first literal `?` or `#`) | Rejects percent-encoded slash (`%2F`/`%2f`) and percent-encoded backslash (`%5C`/`%5c`). `InternalRoute::from_segments` percent-encodes each segment and still enforces path restrictions (segments containing `/` or `\` are rejected). |
| Query (after literal `?` up to `#`) | Permits well-formed `%5C` and `%5c` as data; preserves admitted bytes verbatim without decoding or rewriting hex case. |
| Fragment (after literal `#`, including later `?`) | Permits well-formed `%5C` and `%5c` as data without reinterpreting it as query parameters. |
| Rejected everywhere | Raw `\`, raw ASCII control bytes, raw ASCII space (`0x20`), percent-encoded ASCII controls (`%00`..`%1F`, `%7F`), and missing or malformed `%` escapes. |

Single-decode discipline: `InternalRoute::parse` validates already-encoded
routes in one linear pass and never decodes or normalizes them. A literal
`%5C` encoded in query data as `%255C` remains literal `%5C` after Phoenix's
single query decode; applications must not run a second URL decode. HTML
attribute escaping runs separately when rendering `href` or `action`.

## Nested browser record decoding

Derived `Assigns` records used inside `LiveEvent` payloads (for example,
Phoenix form inputs such as `draft[label]` or `draft[limits][count]`) decode
each declared field via `read_named_field` against the shared
`ProjectionBudget` and `MapLookupBudget`:

| Declared field presence in nested map | Result |
| --- | --- |
| Atom key only | Decode value with the field's `Field` implementation. |
| UTF-8 binary key only | Decode value with the field's `Field` implementation. |
| Both atom and binary aliases present | Reject with `ViewErrorKind::InvalidField`, even when both values are equal or `nil`. |
| Neither alias present | Invoke `Field::missing`: `Option<T>` becomes `None`; required fields fail with `ViewErrorKind::InvalidField`. |

Additional rules:

- Different declared fields in the same nested record may mix atom and binary
  keys without conflict; unknown keys are ignored (while map lookups still
  charge their candidate cohorts to `MapLookupBudget`).
- No implicit scalar coercion occurs: browser numbers and checkbox values arrive
  as strings and must be decoded as `String` and parsed explicitly.
- Root socket assigns (`Assigns::decode` / `Payload::assign`) remain strictly
  atom-keyed, and `Payload::get` remains strictly binary-keyed.
- Writers (`Assigns::fields` / `Field::write`) always emit compile-time
  atom-keyed maps with explicit `nil` atoms for `Option::None` so Phoenix
  clears prior assigns cleanly. Untrusted input keys are never interned as
  atoms.

## Native term decode diagnostics

The native codecs behind `Decode` (`RowKey`, `KeyedRows<A>`, and the text
wrappers `InternalRoute`, `ExternalUrl`, `Href`, `SvgNumber`, `SvgPath`,
`ViewBox`, `Translate`) report malformed BEAM terms as
`dreamvm::codec::DecodeError` and never return partial values. Text wrappers
name themselves on failure: `WrongType` with `expected` set to `"validated
internal route"`, `"validated external URL"`, `"validated href"`, `"validated
SVG number"`, `"validated SVG path"`, `"validated SVG viewBox"`, or `"validated
SVG translate"`, and `actual` of `"invalid text"` (or `"oversized binary"` for
a route/URL/path past its 65,536-byte cap). `RowKey` keeps the integer
decoder's diagnostics: an integer past `i64` reports
`OutOfRange { target: "i64" }`, non-UTF-8 key bytes report `InvalidUtf8`, and
any other shape reports a generic `WrongType`.

## Callback contracts

| Callback | Context | Returns |
| --- | --- | --- |
| `prepare_mount`, `prepare_params` | `&mut MountCtx<'_>` | `Result<MountDecision<MountInput, Assigns>, ViewError>` or `Result<ParamsDecision<ParamsInput, Assigns>, ViewError>` |
| Async `mount`, `handle_params`, `handle_event`, `handle_info` | `&mut ViewCtx<'_>` | `Result<ViewReady<Assigns>, LiveViewError>` |

`#[live_view]` implements the trait and registers the view from an inherent
impl. Declare `render() -> &'static Template<Assigns>` and `mount(input, ctx)`.
The attribute decodes `params`, `session`, and `connect_params` in that order.
Mount receives `()` for zero declarations, a single value for one, and a
tuple for multiple. The connect params value is `Option<C>`. A disconnected
mount gets `None`. A connected mount decodes `C` and checks its required fields.
An optional `handle_params(input, route, assigns, ctx)` gets the declared
`route_params` type, or `()`. A synchronous handler receives `MountCtx`.
An async handler receives `ViewCtx`.

- **`MountCtx`:** The preparation callbacks can read scoped `Payload` values
  with `get` and `decode`. A `Ready` decision publishes the result in the
  calling process's turn. A `Continue` decision hands owned input to the
  async callback. `ParamsDecision::Unchanged` leaves socket assigns in place.
  Linked ready decisions encode on the caller's heap. Dev-reload leaf
  callbacks return through the host's finish path with the same wire reply
  and paired render generation.
- **Host assigns:** `ctx.host_assign::<T>("key")` reads a host-side socket
  assign by atom key. Absent keys invoke `T::missing` (`Option<T>` yields
  `Ok(None)`; required types fail). `ctx.try_host_assign::<T>("key")` returns
  `HostAssign::Absent`, `HostAssign::Nil`, or `HostAssign::Present(val)`,
  classifying the map entry before decoding. Keys longer than 255 characters
  return `ViewErrorKind::InvalidField`. Available in `mount` and `handle_params`.
- **Flash ops:** `ctx.put_flash("kind", "message")`, `ctx.clear_flash()`, and
  `ctx.clear_flash_key("kind")` queue ordered `FlashOp` values applied by the
  adapter before navigation. Preparation queues carry into ready,
  unchanged, and async replies. `ViewReady::clear_flash()` replaces earlier
  queued ops.
- **Live action:** `ctx.live_action()` returns the atom name from
  `socket.assigns.live_action`, or `None` when the route declares no action.
  Available in `MountCtx` (mount, handle_params) and `ViewCtx` (handle_event,
  handle_info). Explicit `:nil` maps to `None`.
- **`ViewCtx`:** `call`, `send`, `apply`, `apply_caught`, `apply_mfa_caught`,
  `call_fun`, `call_fun_caught`, `sleep`, `pdict_get`, and `pdict_put` run on
  the Phoenix process, as do `#[import(process)]` functions from
  `#[beam_module]`. `bif()` lends the underlying `BifAsyncCtx` to helpers
  shared with `#[bif]` functions. Each operation borrows the context mutably,
  so two cannot be pending at once, and the context cannot outlive its
  callback.
- **Caller identity:** a service sees the Phoenix process as its caller and
  reads it with `ServiceContext::client_pid()`. Treat the pid as an address
  for replies and monitors, not as proof of authorization; pass and validate
  application claims in the request.
- **Failures:** `LiveViewError::View` raises `badarg` or `system_limit`.
  `LiveViewError::Beam` re-raises a BEAM exception with its class, reason, and
  stacktrace, and raises `exit(timeout)` for a `call` timeout. No failure
  publishes assigns or effects. After a caught exception the callback can keep
  awaiting.
- **Cancellation:** when the Phoenix process exits or the VM stops, a suspended
  callback's future is dropped once and publishes nothing. Requests a service
  already accepted are not cancelled, and late replies are discarded.
- **Hot reload:** under `dreamvm dev`, a suspended callback finishes in the
  code it started in, and Phoenix renders its result with that same code, even
  if the reload renamed an assign. The first render by new code sends every
  value again. Each view name belongs to one crate. Loading a crate that reuses
  another crate's view name, or registers a name twice, fails and leaves the
  running views unchanged. Only VMs with dev reload enabled serve views from
  hot-reloaded crates.
- **Single navigation action per `ViewEffects`:** `ViewEffects` carries ordered
  `push_event` calls and at most one navigation (`push_patch` or
  `push_navigate` to an `InternalRoute` with `replace: bool`). Attempting to
  queue a second navigation returns `ViewErrorKind::MultipleNavigation`.
- **Error types:** `ViewError`, `LiveViewError`, and `ListVisitError<E>`
  implement human-readable `Display` and `std::error::Error` (with `source()`
  on `LiveViewError` and `ListVisitError::Visitor`).
- **`EventOutcome::NoReply` rules:** `ViewReady::reply(payload)` accepts any
  `IntoIterator<Item = (impl AsRef<str>, impl Into<Value>)>` with eager budget
  admission and is permitted only from `handle_event`. `mount`, `handle_params`, and `handle_info` must return
  `EventOutcome::NoReply`.
- **Disconnected SSR fast path for `KeyedRows<A>`:** `Template::render_html`
  and disconnected HTTP renders (`__dreamvm_connected__: false` with
  `track: false`) still enforce `KeyedRows` bounds and `ViewErrorKind::DuplicateKey`
  validation, while skipping per-row key/snapshot diff baseline cloning.

## Authoring helpers

- `payload! { "count" => count, "filter" => &filter }` gives reply and push
  builders a heterogeneous payload. Each expression is evaluated once.
  Borrowed text is copied after admission and Phoenix applies the last value
  for a duplicate key. `reply_record` and `push_event_record` accept named
  `Field` records on `ViewCtx` and `ViewReady`.
- `#[assigns(beam_codec)]` and `#[field(beam_codec)]` opt into native
  `dreamvm::codec::{Encode, Decode}` implementations. The native codec omits
  absent `Option<T>` fields. LiveView assigns continue to write `nil` for
  those fields so Phoenix can clear the previous value.
- `KeyedRows::get_mut` and `iter_values_mut` expose mutable values while the
  collection retains each key and the original row order.
- `ViewCtx::try_extension::<T>()` reads a VM extension and reports a
  dev-reload restriction. `pubsub::subscribe` subscribes the current
  Phoenix process when called from a connected callback.
- `Template::static_events()` lists literal Phoenix event bindings.
  `Template::assert_events_valid::<Event>()` can run in a const block to
  check them against the derived event names. `LiveView::assert_events_valid()`
  checks the view's template when called from Rust.

## Explicit view registration for library crates

In `dreamvm-liveview` 0.1, `#[live_view]` and `register_live_view!` both use
`inventory` for link-time registration. The linker can discard an object file
from an `.rlib` (a compiled Rust static library archive) if nothing in the
executable references it. Define `LiveViewRegistration` descriptors in a static
slice to keep a reference to each view's compiled callbacks. Call
`register_views` in the Rust executable before starting DreamVM.

```rust
use dreamvm_liveview::prelude::*;

#[derive(Assigns)]
struct CounterAssigns { count: i64 }

struct Counter;

#[live_view(name = "counter")]
impl Counter {
    fn render() -> &'static Template<CounterAssigns> {
        heex!(CounterAssigns, "<p>{@count}</p>")
    }

    fn mount(_: (), ctx: &MountCtx<'_>) -> Result<ViewReady<CounterAssigns>, ViewError> {
        Ok(ctx.view_ready(CounterAssigns { count: 0 }))
    }
}

static VIEWS: &[LiveViewRegistration] = &[LiveViewRegistration::of::<Counter>()];

fn main() -> Result<(), RegistrationError> {
    register_views(VIEWS)?;
    Ok(())
}
```

- `LiveViewRegistration::of::<V>()` is a `const` constructor for any
  `V: LiveView`. The descriptor is `Copy + Clone + Debug`. Use `name()` for
  the Phoenix view key and `fingerprint()` for the key and template fingerprint.
- Registering the same type by name is idempotent within a slice, across calls,
  and alongside the registration from `#[live_view]` or `register_live_view!`.
- A batch adds all its entries atomically. A name already claimed by a
  different type, or made ambiguous by multiple inventory entries, returns
  `RegistrationError::DuplicateName` and rejects the whole batch. Within each
  validation phase, the first collision in slice order is reported.
- Linked dispatch checks the explicit table before inventory. The host's dev
  router serves hot-reloaded views when linked dispatch cannot resolve the name.

## Related reading

- [Phoenix and LiveView guide](../../guides/phoenix-liveview.md)
- [Phoenix and Rust LiveView example](../../../examples/phoenix-rust-liveview/)
- [Write Rust functions that BEAM code can call](https://github.com/erly-dreamer/dreamvm/blob/main/docs/reference/rust-sdk/native-functions.md)
- [Build a mixed Rust and BEAM application](https://github.com/erly-dreamer/dreamvm/blob/main/docs/reference/rust-sdk/assembly.md)
