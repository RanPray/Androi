# androgpu/reims

iDroid's GPU path, taken over so that iOS draws on the phone's GPU soon, while androgpu's own
driver (`../bundle`) grows. From [iDroid](https://github.com/tiann/iDroid) (GPL-3.0): `gpu/`
(the patches to reims-vgpu and metal2vulkan, `gpu-host`, the bundle's compat headers),
`scripts/build-gpu.sh`, `scripts/gpu-sources.sh` and two headers of its kernel (`kernel/`).
[reims-vgpu](https://github.com/steelbrain/reims-vgpu) and
[metal2vulkan](https://github.com/steelbrain/metal2vulkan) are their authors', under the GNU
GPL version 2 or later or the GNU LGPL version 3 or later.

```
iOS process                          androk                     gpu-host (app process)
  Metal                                the accelerator's          libreims_vgpu.so:
  reims-graphics.bundle  -- IOKit -->  user clients       --->    Metal's commands on Vulkan
```

CI builds it: `scripts/gpu-sources.sh reims-vgpu metal2vulkan`, then `scripts/build-gpu.sh lib host`
on Linux and `IOS_MIN=18.0 scripts/build-gpu.sh bundle` on macOS.
