# temps

A terminal app that shows the weather forecast for climbing crags and picks the best days to go.

- Forecasts from [Open-Meteo](https://open-meteo.com)
- Crag search from [OpenBeta](https://openbeta.io)
- Optional current location from a Starlink dish's GPS (turn on "Allow access on local network" in the Starlink app under Settings > Advanced > Debug Data > Starlink Location)

## Install

Download the archive for your platform from [Releases](https://github.com/toddmoy/temps/releases/latest), unpack it, and run `temps`.

On macOS, the binary is unsigned. If Gatekeeper blocks it, run `xattr -d com.apple.quarantine temps`.

## Build from source

```sh
cargo run --release
```

## License

MIT
