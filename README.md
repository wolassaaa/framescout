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

## 支持的相机

显示用 JPEG，RAW 按同名配对：佳能 CR2/CR3/CRW、索尼 ARW/SRF/SR2、尼康 NEF/NRW、富士 RAF、松下 RW2、奥林巴斯 ORF、宾得 PEF、DNG，以及哈苏、三星、适马、飞思等。完整列表见 `crates/core/src/formats.rs`。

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
