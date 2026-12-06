# dotzuki-renderer

Game Boy-inspired tile, sprite, CJK pixel-font, and schema-v2 UI layout renderer for [dotzuki](https://github.com/liuyanghejerry/dotzuki).

## Overview

Provides framebuffer-level drawing primitives, 1bpp/2bpp/4bpp/RGBA resource decoding, `WalkSprite` character animation, dynamic and static UI layout rendering, and an optional `pixels` + `winit` desktop GPU loop (`gpu` feature).

## Usage

```toml
[dependencies]
dotzuki-renderer = "0.12"
```

## Documentation

- [Documentation](https://dotzuki.com/stable/)
- [API Reference (docs.rs)](https://docs.rs/dotzuki-renderer)

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
