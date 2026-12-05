# FrameScout

本地优先的照片筛选工具，面向 RAW+JPEG 同拍的摄影师（尤其是赛车、体育这类大量连拍）。插卡或选文件夹 → 快速浏览相机 JPEG → 筛掉废片、挑出最好的、打标签 → 交给 Lightroom。全程不解码 RAW，原图只读。

v2 正在按 [重建计划](docs/plans/2026-11-rebuild-plan.md) 分步开发，进度见 [STATUS](docs/STATUS.md)。v1 代码保留在 git 标签 `legacy-v1`。

## 运行

需要 Node.js 20+、Rust（MSVC 工具链）和 WebView2（Windows 11 自带）。

```bash
npm install
npm run app
```

## 检查

```bash
npm run check
```

用真实照片测速（只读，库和缓存放在临时目录）：

```bash
cargo run --release -p framescout-core --example bench_import -- "D:\Photos\某次拍摄" 200
```

翻图速度（单张视图里从按下方向键到新照片上屏）不开窗口也能测，需要先生成 `.demo/` 演示数据（见文末）：

```bash
npm run measure:flips
```

在桌面程序里筛片时，单张视图下按 `I`，信息面板底部会显示这台机器上实际的翻图统计。

存储卡导入用真实文件测：拷贝前 N 张到目标文件夹，再逐个对哈希，并确认卡上文件的大小和时间没变：

```bash
cargo run --release -p framescout-core --example bench_card_copy -- "E:\" "D:\Photos\2026\2026-11-30 测试" 100
```

清晰度速检的阈值用真实照片核对（只读）：测一个文件夹里均匀抽出的 N 张，输出 `scores.csv`，以及最糊、阈值附近和最清晰的几张小图，方便用眼睛对一遍：

```bash
cargo run --release -p framescout-core --example sharpness_scan -- "D:\Photos\某次拍摄" "D:\清晰度检查" 400
```

## 清晰度速检

导入后，每张照片在生成缩略图时顺带测一次清晰度（拉普拉斯方差，取画面里最清楚的一块），不用等，也不影响翻图。

- 缩略图角上：`失焦`（建议淘汰，画面里没有一处清楚）、`存疑`（建议看一眼）、`最清晰`（这组连拍里最清楚的一张）。叠放连拍时，封面默认就是最清晰的那张。
- 筛选栏可以隐藏建议淘汰的、只看存疑的，也可以按清晰度排序。按 `I` 能看到数值和原因。
- 慢门（慢于 1/250 秒，可能是追焦）不会被建议淘汰。如果连最清楚的地方也只在一个方向上清楚（车被拖出了线，追焦没跟住），会标`存疑`请你看一眼。
- 只是建议，不会自动打标。你保留过的照片不再提示。要批量处理，先筛出来，`Ctrl+A` 全选，按 `X`，`Ctrl+Z` 可以撤销。

## 安装包

```bash
npx tauri build
```

生成 `target\release\bundle\nsis\FrameScout_<版本>_x64-setup.exe`，装到当前用户下，不需要管理员权限。安装包还没有代码签名，Windows 会先弹出安全提示。`scripts\sandbox-install.ps1` 会在 Windows 沙盒（一台用完即弃的干净 Windows）里打开它，用来检查干净机器上能不能装、能不能跑。每次推送，GitHub Actions 都会跑全部检查并生成安装包；打 `v*` 标签时还会把安装包挂到一个草稿 Release 上。

## 支持的相机

显示用 JPEG，RAW 按同名配对：佳能 CR2/CR3/CRW、索尼 ARW/SRF/SR2、尼康 NEF/NRW、富士 RAF、松下 RW2、奥林巴斯 ORF、宾得 PEF、DNG，以及哈苏、三星、适马、飞思等。完整列表见 `crates/core/src/formats.rs`。

## 从存储卡导入

插卡几秒后弹出导入页（也可以在首页点"从存储卡导入"，选卡上的任意文件夹）。照片拷到 `<照片根目录>\年\年-月-日 拍摄名\`，拷完第一张就可以开始筛。

- 卡上的文件只读不改。每个文件先用临时名写入，再从磁盘读回（不走系统缓存）比对哈希，一致才改成正式文件名。每个文件的哈希记在程序数据目录的 `imports\` 里。
- 目标位置已有的文件绝不替换。同名同大小的文件比对哈希，一致就跳过，所以同一张卡再导一次只做校验；同名的其他文件（别的日子的 `IMG_0001.JPG`、另一台相机的 RAW）会让这张照片整张不拷，免得 RAW 配错 JPEG。
- 拔卡或者目标盘断开时，拷贝停在文件之间并说明原因；再导一次会接着拷剩下的。视频不拷贝。

## 收尾

筛完后按 `F`：页面先列出保留、淘汰（以及会腾出多少空间）和未标的张数，确认后才执行，执行完可以撤销。

- 淘汰的照片整张移入 Windows 回收站：JPEG、同名 RAW 和 XMP 一起走。不会永久删除。
- 照片在存储卡、可移动盘或网络盘上，或者那个盘的回收站被关掉时，会拒绝移动并说明原因。
- 淘汰的照片加起来超过回收站剩下的空间时，整批都不移动：回收站放满后 Windows 会把最早放进去的文件永久删除。清大拍摄前，先在"回收站 → 属性"里把照片所在盘的容量调到够用。
- 星级、色标和保留标记写进 RAW 旁的 `.xmp`。已有的 `.xmp` 只改这三项，其余内容原样保留。
- 只有 JPEG、没有 RAW 的照片不写 XMP：Lightroom Classic 不读取 JPEG 旁的 XMP。

## 许可

MIT

## 界面开发（演示模式）

不启动桌面程序也能在浏览器里改界面：先从真实文件夹抽样生成演示数据（只读原图，输出到不会提交的 `.demo/`），再运行开发服务器。

```bash
cargo run --release -p framescout-core --example export_demo -- .demo 160 "D:\Photos\某次拍摄"
npm run dev
```
