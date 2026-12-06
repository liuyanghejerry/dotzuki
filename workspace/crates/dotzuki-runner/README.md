# dotzuki-runner

Zero-Rust game project runtime and native player binary (`dotzuki-player`) for [dotzuki](https://github.com/liuyanghejerry/dotzuki).

## Overview

Loads `.dotzuki-editor.json` manifests, data tables, Tiled maps, DSL scenes, `rules.ron` battle rules, and chiptune or streamed audio into a playable `RunnerGame` state machine, plus a deterministic headless runner for tests and CI.

## Usage

```toml
[dependencies]
dotzuki-runner = "0.12"
```

## Documentation

- [Documentation](https://dotzuki.com/stable/)
- [API Reference (docs.rs)](https://docs.rs/dotzuki-runner)

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
