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

## 支持的相机

显示用 JPEG，RAW 按同名配对：佳能 CR2/CR3/CRW、索尼 ARW/SRF/SR2、尼康 NEF/NRW、富士 RAF、松下 RW2、奥林巴斯 ORF、宾得 PEF、DNG，以及哈苏、三星、适马、飞思等。完整列表见 `crates/core/src/formats.rs`。

## 许可

MIT

## 界面开发（演示模式）

不启动桌面程序也能在浏览器里改界面：先从真实文件夹抽样生成演示数据（只读原图，输出到不会提交的 `.demo/`），再运行开发服务器。

```bash
cargo run --release -p framescout-core --example export_demo -- .demo 160 "D:\Photos\某次拍摄"
npm run dev
```
