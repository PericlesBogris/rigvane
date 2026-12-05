# PawnIO modules: AMDFamily17 and IntelMSR

`AMDFamily17.bin` and `IntelMSR.bin` are the official signed builds of two PawnIO modules.
VitalPane Sensor loads the one for the PC's CPU into the PawnIO driver to read the CPU
temperature: `AMDFamily17` on AMD family 17h-1Ah processors (Ryzen, Threadripper, EPYC),
`IntelMSR` on Intel Core and newer.

- Version: PawnIO.Modules 0.2.12 (`release_0_2_12.zip`)
- Download: https://github.com/namazso/PawnIO.Modules/releases/tag/0.2.12
- Source: https://github.com/namazso/PawnIO.Modules/blob/0.2.12/AMDFamily17.p and
  https://github.com/namazso/PawnIO.Modules/blob/0.2.12/IntelMSR.p
- SHA-256 of `AMDFamily17.bin`: `dae74615761b78bdf064dfb3e136252ddcc6fc727d88f14738d0e5800d427a91`
- SHA-256 of `IntelMSR.bin`: `30a5a302283de1e080dfee99e686eca91d7e53e911095cb91a320fb961f1ce12`
- License: LGPL-2.1-or-later (see `LICENSE`)

A test in `sensor/src/files.rs` checks both hashes. From `IntelMSR` the sensor calls only
`ioctl_read_msr`, for the three temperature registers (0x1A2, 0x1B1, 0x19C) and the two
package power registers (0x606 power unit, 0x611 package energy). From `AMDFamily17` it calls
`ioctl_read_smn` for the temperature (0x59800) and `ioctl_read_msr` for the package power
(0xC0010299 power unit, 0xC001029B package energy). Both modules can also write a few
registers; VitalPane Sensor never calls those functions.

The PawnIO driver itself is not included. When it is missing, VitalPane downloads
the official installer and the elevated sensor runs it only after checking it:

- Version: PawnIO 2.2.0 (`PawnIO_setup.exe`, 3,410,960 bytes)
- Download: https://github.com/namazso/PawnIO.Setup/releases/tag/2.2.0
- SHA-256: `1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032`
- Signed by: namazso.eu (namazso)

These values live in `proto/src/lib.rs` (`pawnio_setup`). To move to a newer PawnIO,
update them there and here.
