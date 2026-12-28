# 第三方授權聲明

## ViewRS

看圖視窗（`src/viewer/` 的 `decoder.rs`、`viewport.rs`、`scanner.rs`、`metadata.rs`）改自 [ViewRS](https://github.com/pandaJS404/ViewRS) v0.2.36，commit [`24345f30cb6b6f69355383e67efd048b6b4eba29`](https://github.com/pandaJS404/ViewRS/tree/24345f30cb6b6f69355383e67efd048b6b4eba29)；`window.rs` 的操作方式也參考它。沒有使用 ViewRS 的圖示、名稱與更新程式。ViewRS 以 MIT 授權：

```
MIT License

Copyright (c) 2026 ViewRS Contributors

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

## kamadak-exif、mutate_once

看圖視窗用 [kamadak-exif](https://github.com/kamadak/exif-rs) 讀 EXIF（它相依同作者的 mutate_once，Copyright (c) 2019 KAMADA Ken'ichi.），兩者都是 BSD-2-Clause，條文相同：

```
Copyright (c) 2016-2023 KAMADA Ken'ichi.
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:
1. Redistributions of source code must retain the above copyright
   notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in the
   documentation and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS ``AS IS'' AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
ARE DISCLAIMED.  IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
SUCH DAMAGE.
```

## Throttle

`src/netcontrol/` 的流量控制引擎參考 [Throttle](https://github.com/FrancescoCoding/Throttle) 重寫：封包對應到程式的方式、權杖桶限速與佇列、WinDivert 的使用方式與錯誤說明。Throttle 以 MIT 授權：

```
MIT License

Copyright (c) 2026 Francesco Gruosso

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

---

This product bundles WinDivert (WinDivert.dll, WinDivert64.sys, and its import
library and headers under vendor/), which is a separate work licensed under the
GNU Lesser General Public License v3 (with a dual GPL/proprietary option).
Throttle links to WinDivert dynamically and ships it as a separate, replaceable
component; it is not statically linked into the Throttle binary. See
vendor/WinDivert-2.2.2-A/LICENSE for its full terms.
```

## WinDivert

限速與斷網功能使用 [WinDivert](https://github.com/basil00/WinDivert) 2.2.2（作者 basil00），採 LGPL v3 或 GPL v2 雙授權（由使用者擇一）。

WinRestSetting 的 exe 與 release 都**不包含** WinDivert。使用者在網路面板按「開始」時，程式才從 WinDivert 官方的 GitHub release 下載原封不動的 `WinDivert-2.2.2-A.zip`，並在執行時動態載入其中的 `WinDivert.dll`。授權全文與原始碼在該專案的 [LICENSE](https://github.com/basil00/WinDivert/blob/master/LICENSE) 與原始碼庫。
