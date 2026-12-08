# Changelog

`dreamvm-liveview`'s public release history follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.1.0] - 2026-12-08

### Added

- Write Phoenix LiveView state, callbacks, and HTML/SVG templates in Rust on
  Phoenix's original LiveView process via `#[live_view]`, `#[derive(Assigns)]`,
  `#[derive(Field)]`, `#[derive(LiveEvent)]`, `heex!`, and `heex_svg!`.
- Support synchronous and async `mount`, `handle_params`, `handle_event`, and
  `handle_info` callbacks with `MountDecision`, `ParamsDecision`, flash
  messages, navigation, stateless components, keyed rows, and Phoenix streams
  (`LiveStream`).
- Register views automatically with `#[live_view]` or explicitly across
  multi-crate workspaces with `LiveViewRegistration` and `register_views`.
- Connect Rust views to Phoenix routers with `use DreamVM.LiveView` and test
  wire and stream parity against Phoenix LiveView `1.1.x` and `1.2.x`.
