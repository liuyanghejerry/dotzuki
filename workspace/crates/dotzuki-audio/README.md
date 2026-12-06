# dotzuki-audio

Audio engine for [dotzuki](https://github.com/liuyanghejerry/dotzuki): 4-channel Game Boy APU synthesis, declarative `TrackDef` sequencer, and optional streamed WAV/OGG/FLAC/MP3 mixing (`modern-audio` feature).

## Usage

```toml
[dependencies]
dotzuki-audio = { version = "0.12", features = ["serde", "cpal", "modern-audio"] }
```

## Documentation

- [Audio Guide](https://dotzuki.com/stable/how-to/audio.html)
- [API Reference (docs.rs)](https://docs.rs/dotzuki-audio)

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
