# dotzuki-engine

Core game-agnostic JRPG engine traits and data structures for [dotzuki](https://github.com/liuyanghejerry/dotzuki).

## Overview

`dotzuki-engine` defines the `GameData` provider traits, tilemap/camera/collision/trigger logic, the deterministic Showdown-style battle effect-stack (`battle::stack`), party/item/shop/equipment systems, save slots, and link-play transport abstractions. The crate compiles on `no_std` targets (`alloc` + `core`, zero platform or GPU dependencies).

## Usage

```toml
[dependencies]
dotzuki-engine = "0.12"
```

## Documentation

- [Documentation](https://dotzuki.com/stable/)
- [API Reference (docs.rs)](https://docs.rs/dotzuki-engine)

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
