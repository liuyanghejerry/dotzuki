# dotzuki-rules

Declarative RON battle-rule loader and closed-vocabulary effect-stack interpreter for [dotzuki](https://github.com/liuyanghejerry/dotzuki).

## Overview

`dotzuki-rules` parses `rules.ron` files into runtime `Effect` definitions executed on `dotzuki_engine::battle::stack`, covering type charts, resource costs, status hooks, stat boosts, predicates, and optional hot-reload or compile-time code generation.

## Usage

```toml
[dependencies]
dotzuki-rules = "0.12"
```

## Documentation

- [Documentation](https://dotzuki.com/stable/)
- [API Reference (docs.rs)](https://docs.rs/dotzuki-rules)

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
