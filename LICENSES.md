# Third-party licences

Tome & Tile itself is AGPL-3.0-only (see `LICENSE` and [ADR 0009](docs/adr/0009-extensions-and-license.md)).
This file lists the front-end packages that ship inside the web build and their licences. All of
them are permissive and compatible with the AGPL.

## 3D dice animation (`web/`, ADR 0006)

| Package | Version | Licence | Why it is here |
| --- | --- | --- | --- |
| `@3d-dice/dice-box-threejs` | 0.0.12 | MIT | The dice animation. It is loaded only when the first roll is animated, from `web/src/lib/dice3d/library.ts`. |
| `three` | 0.143.0 | MIT | Required by the package above (already bundled inside its build; installed because the package lists it). |
| `cannon-es` | 0.20.0 | MIT | Required by the package above (same as `three`). |

The package draws plain coloured dice. It loads no textures, sounds, workers or wasm, so nothing
from it is copied into the build's static files.
