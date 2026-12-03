# Third-party notices

Bus Channel Strip is licensed under GPL-3.0-or-later (see [LICENSE](LICENSE)). It includes, and is built
with, the third-party work listed here. Each keeps its own license and copyright.

## Airwindows ButterComp2

The ButterComp2 compressor algorithm (the Classic model only; the VCA, Optical and FET models are separate
code) comes from Airwindows by Chris Johnson: <https://github.com/airwindows/airwindows>. It is compiled into the plugin
from `cpp/buttercomp2.cpp` and `cpp/buttercomp2.h`, adapted for use through an `extern "C"` wrapper and
extended here (parameter ramps, input safeguards, release at Compress 0, gain-reduction metering). Airwindows is released under the MIT
license, which is compatible with the GPL, so the combined plugin is distributed under GPL-3.0-or-later while
this code remains available under the MIT license below.

```
MIT License

Copyright (c) 2018 Chris Johnson

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Other dependencies

The Rust crates used to build the plugin (NIH-Plug, vizia and others) are under their own licenses; see each
crate's repository and `Cargo.lock` for the exact versions.
