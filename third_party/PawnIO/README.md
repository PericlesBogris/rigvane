# PawnIO module: AMDFamily17

`AMDFamily17.bin` is the official signed build of the `AMDFamily17` PawnIO module.
VitalPane Sensor loads it into the PawnIO driver to read the CPU temperature of
AMD family 17h-1Ah processors (Ryzen, Threadripper, EPYC).

- Version: PawnIO.Modules 0.2.12 (`release_0_2_12.zip`)
- Download: https://github.com/namazso/PawnIO.Modules/releases/tag/0.2.12
- Source: https://github.com/namazso/PawnIO.Modules/blob/0.2.12/AMDFamily17.p
- SHA-256: `dae74615761b78bdf064dfb3e136252ddcc6fc727d88f14738d0e5800d427a91`
- License: LGPL-2.1-or-later (see `LICENSE`)

The PawnIO driver itself is not included. When it is missing, VitalPane downloads
the official installer and the elevated sensor runs it only after checking it:

- Version: PawnIO 2.2.0 (`PawnIO_setup.exe`, 3,410,960 bytes)
- Download: https://github.com/namazso/PawnIO.Setup/releases/tag/2.2.0
- SHA-256: `1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032`
- Signed by: namazso.eu (namazso)

These values live in `proto/src/lib.rs` (`pawnio_setup`). To move to a newer PawnIO,
update them there and here.
