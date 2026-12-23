# 第三方授權聲明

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
