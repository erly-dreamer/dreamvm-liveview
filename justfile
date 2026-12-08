export CARGO_TARGET_DIR := env("CARGO_TARGET_DIR", home_directory() / "dream-liveview-disk")
export TMPDIR := CARGO_TARGET_DIR / "tmp"
export ERL_CRASH_DUMP := "/dev/null"
export CARGO_BUILD_JOBS := env("CARGO_BUILD_JOBS", "4")
export NEXTEST_TEST_THREADS := env("NEXTEST_TEST_THREADS", "4")

check: fmt clippy test

fmt: _build-env
    cargo fmt --all -- --check

clippy: _build-env
    cargo clippy --workspace --all-targets -- -D warnings

test: _build-env
    cargo nextest run --workspace --no-fail-fast

liveview-parity-check: _build-env
    cargo clippy --manifest-path acceptance/liveview_parity/Cargo.toml --all-targets -- -D warnings

[private]
_build-env:
    #!/usr/bin/env bash
    set -euo pipefail
    target_dir="$(realpath -m "$CARGO_TARGET_DIR")"
    if [[ "$CARGO_TARGET_DIR" != /* || "$target_dir" == "$PWD" || "$target_dir" == "$PWD/"* ]]; then
        echo "Set CARGO_TARGET_DIR to an absolute path outside this checkout" >&2
        exit 1
    fi
    mkdir -p "$TMPDIR"

[private]
_liveview-parity-beam version="1.1.30": _build-env
    #!/usr/bin/env bash
    set -euo pipefail
    fixture=acceptance/liveview_parity/beam
    if [[ "{{version}}" == "1.2.14" ]]; then
        cache="$CARGO_TARGET_DIR/liveview-parity-beam-1.2"
        beam_root="$cache/test"
        mkdir -p "$cache"
        dreamvm_repo="${DREAMVM_REPO_DIR:-acceptance/liveview_parity/../../../dreamvm}"
        # Reuse the release fixture's locked LiveView package with the parity app's other deps.
        awk '/^  "phoenix_live_view":/ {
            if (FNR == NR) { liveview = $0; next }
            if (liveview !~ /"1[.]2[.]14"/) exit 1
            print liveview; replaced = 1; next
        } FNR != NR { print }
        END { if (!replaced) exit 1 }' \
            "$dreamvm_repo/acceptance/phoenix_app/mix.lock" "$fixture/mix.lock" > "$cache/mix.lock"
        lock="$cache/mix.lock"
        export DREAMVM_LIVEVIEW_PARITY_LOCK="$lock"
    else
        cache="$CARGO_TARGET_DIR/liveview-parity-beam"
        beam_root="${DREAMVM_LIVEVIEW_PARITY_BEAM_ROOT:-$cache/test}"
        lock="$fixture/mix.lock"
    fi
    export MIX_ENV=test MIX_BUILD_PATH="$(realpath -m "$beam_root")" MIX_DEPS_PATH="$cache/deps"
    mkdir -p "$MIX_BUILD_PATH" "$MIX_DEPS_PATH"
    lock_sha="$(sha256sum "$lock" | cut -d ' ' -f 1)"
    stamp_file="$MIX_DEPS_PATH/.mix-lock.sha256"
    if [[ ! -d "$MIX_DEPS_PATH/phoenix_live_view" || ! -f "$stamp_file" || "$(cat "$stamp_file")" != "$lock_sha" ]]; then
        (cd "$fixture" && (HEX_OFFLINE=1 mix deps.get || mix deps.get))
        printf '%s\n' "$lock_sha" > "$stamp_file"
    fi
    cd "$fixture"
    mix compile

liveview-parity *ARGS: _liveview-parity-beam
    #!/usr/bin/env bash
    set -euo pipefail
    export DREAMVM_LIVEVIEW_PARITY_BEAM_ROOT="${DREAMVM_LIVEVIEW_PARITY_BEAM_ROOT:-$CARGO_TARGET_DIR/liveview-parity-beam/test}"
    RUST_MIN_STACK=16777216 CARGO_PROFILE_TEST_OPT_LEVEL=1 cargo test --manifest-path acceptance/liveview_parity/Cargo.toml --test liveview_wire {{ ARGS }} -- --test-threads=1

liveview-parity-browser *ARGS: _build-env
    #!/usr/bin/env bash
    set -euo pipefail
    : "${DREAMVM_PLAYWRIGHT_MODULE:?set to an installed Playwright module}"
    : "${DREAMVM_CHROMIUM:?set to a Chromium executable}"
    just _liveview-parity-beam
    export DREAMVM_LIVEVIEW_PARITY_BEAM_ROOT="${DREAMVM_LIVEVIEW_PARITY_BEAM_ROOT:-$CARGO_TARGET_DIR/liveview-parity-beam/test}"
    RUST_MIN_STACK=16777216 CARGO_PROFILE_TEST_OPT_LEVEL=1 cargo test --manifest-path acceptance/liveview_parity/Cargo.toml --test liveview_browser {{ ARGS }} -- --test-threads=1

liveview-flash-parity: (_liveview-effect-parity "flash")

liveview-stream-parity: (_liveview-effect-parity "stream")

[private]
_liveview-effect-parity suite: _liveview-parity-beam (_liveview-parity-beam "1.2.14")
    #!/usr/bin/env bash
    set -euo pipefail
    run_parity() {
        local root="$1" version="$2"
        local paths=()
        for dir in "$root"/lib/*/ebin; do
            if [[ -d "$dir" ]]; then paths+=(-pa "$dir"); fi
        done
        elixir "${paths[@]}" -e '
          [expected, script] = System.argv()
          :ok = Application.load(:phoenix_live_view)
          actual = to_string(Application.spec(:phoenix_live_view, :vsn))
          if actual != expected, do: raise("expected Phoenix LiveView #{expected}, loaded #{actual}")
          IO.puts("Phoenix LiveView #{actual}")
          Code.require_file(script)
        ' -- "$version" "acceptance/liveview_parity/beam/test_support/{{suite}}_parity.exs"
    }
    run_parity "${DREAMVM_LIVEVIEW_PARITY_BEAM_ROOT:-$CARGO_TARGET_DIR/liveview-parity-beam/test}" "1.1.30"
    run_parity "$CARGO_TARGET_DIR/liveview-parity-beam-1.2/test" "1.2.14"
