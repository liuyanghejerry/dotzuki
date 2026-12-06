# dotzuki-engine-dsl

Game DSL compiler (`.scene`, `.gui`, `.theme`, `.style`, bilingual `@t`) and native AST storyline interpreter for [dotzuki](https://github.com/liuyanghejerry/dotzuki).

## Overview

Compiles `.scene` scripts to JavaScript or executes them directly via a zero-JS native AST interpreter, compiles `.gui` UI layouts to schema v2 JSON (or static Rust layouts), and ships hot-reloadable disk providers plus the `scene_check` validation binary.

## Usage

```toml
[dependencies]
dotzuki-engine-dsl = "0.12"
```

## Documentation

- [Documentation](https://dotzuki.com/stable/)
- [API Reference (docs.rs)](https://docs.rs/dotzuki-engine-dsl)

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
