# 给编程 agent 的配置说明

你（agent）要在这台 Windows 电脑上，替它的主人把 FrameScout 从源码装好、跑起来，并确认它能看主人的照片。主人是摄影师，不一定会编程。给人看的版本是 [INSTALL.md](INSTALL.md)，两份说的是同一件事；这一份多了检查方法和不许做的事。

## 不许做的事

1. **不删、不移动、不改名主人的任何照片**，也不替主人在应用里按“收尾”。验证只用下面第 6 步说的副本。
2. **装软件、下载文件之前先问主人**，说清楚是什么、多大、从哪来：Node.js、Rust、Visual Studio Build Tools（几个 GB）、模型（1.2 GB）、NVIDIA 的两个库。
3. 不改系统设置（页面文件、执行策略、环境变量的永久值）。需要时把做法告诉主人，由主人决定。
4. 不改这个仓库的源码来“让它跑起来”。跑不起来就按“排查”一节找原因；找不到就把自检输出和报错原文交给主人。
5. 不把主人的照片、路径、用户名发到任何网站或服务。

## 步骤和每步的检查

所有命令在 PowerShell 里、仓库根目录下运行。

| 步 | 做什么 | 怎么算成功 |
| --- | --- | --- |
| 1 | 先跑自检，看缺什么：`powershell -ExecutionPolicy Bypass -File scripts\setup-check.ps1`（只读，不下载）。还没克隆仓库时，先做第 2 步的 `git clone`。 | 输出里每行以 `OK` / `WARN` / `FAIL` 开头，退出码是 `FAIL` 的行数。 |
| 2 | 补齐工具：Git、Node.js ≥ 20、Rust（MSVC 工具链，`rustc -Vv` 的 `host` 行含 `msvc`）、Visual Studio Build Tools 的 “Desktop development with C++”。然后 `git clone https://github.com/wolassaaa/framescout.git`，进目录，`npm install`。 | 重开一个终端后自检里这几行都是 `OK`。新装的命令在旧终端里找不到，这不是安装失败。 |
| 3 | 下载模型：`powershell -ExecutionPolicy Bypass -File scripts\get-models.ps1`。连不上 huggingface.co 时加 `-Mirror <镜像地址>`。 | 三行 `OK`，退出码 0。脚本按 `models\manifest.json` 里的 sha256 校验；断了重跑会续传。 |
| 4 | 再跑一次自检。 | 没有 `FAIL`。`WARN` 读一下：内存那条照它说的设 `CARGO_BUILD_JOBS`。 |
| 5 | 启动：`npm run app`。这是长时间运行的命令，放在主人看得见的终端里跑，不要放在会超时的后台任务里。第一次编译时间长，并且要联网下载 ONNX Runtime。 | 终端里出现 `Running ...\target\debug\framescout.exe`，并且桌面上出现 FrameScout 窗口。 |
| 6 | 准备试用数据：请主人指一个照片文件夹，**复制**其中两三百张（JPEG 和同名 RAW）到一个新文件夹，例如 `D:\FrameScoutTrial`。请主人在窗口里点“导入文件夹”选它。 | 缩略图出现；一两分钟后缩略图角上陆续出现“最佳 / 次佳 / 备选 / 淘汰”这类标签。 |
| 7 | 可选，NVIDIA 显卡：`powershell -ExecutionPolicy Bypass -File scripts\get-nvjpeg.ps1`（需要 Python 和 pip；先问主人）。然后重启应用。 | 自检里 `NVIDIA JPEG libraries in ...` 一行是 `OK`。没有也不影响功能，只是后台多占 CPU。 |

做完后告诉主人：装在哪个文件夹、以后怎么启动（进这个文件夹运行 `npm run app`）、模型和缓存各放在哪、哪几步是 `WARN` 以及意味着什么。

## 应用从哪里找东西

- **模型**：先看 `%LOCALAPPDATA%\com.framescout.app\models\`，再从当前目录往上每一级的 `models\`。需要 `owlv2\model.onnx`（找车和人）以及 `clip-b16\vision_model.onnx`、`clip-b16\text_model.onnx`（判糊、按外观分组）。环境变量 `FRAMESCOUT_MODEL` 可以直接指定检测模型文件。没有检测模型时应用照常能手动筛，但没有任何自动标签。
- **检测功能**：只有带 `detector` 特性的构建才有。`npm run app` 等于 `tauri dev --features detector`；`npm run dev` 和不带参数的 `tauri dev` 都没有它。
- **应用的库**：`%LOCALAPPDATA%\com.framescout.app\library.sqlite`，记着导入过的拍摄、标记和检测结果。不要手改。如果你运行在沙箱里，你看到的 `%LOCALAPPDATA%` 可能是沙箱自己的副本，和应用实际用的不是同一份；要查真实的库，在主人的终端里查。
- **缩略图和预览**：照片在固定硬盘上时放在那块盘根目录的 `FrameScoutCache\`；在存储卡或网络盘上时放在 `%LOCALAPPDATA%\com.framescout.app\cache\`，或 `FRAMESCOUT_CACHE` 指的文件夹。删掉会重新生成。
- **NVIDIA 的两个库**：`cudart64_12.dll` 和 `nvjpeg64_12.dll`，依次在 `FRAMESCOUT_NVJPEG_DIR`、程序所在文件夹（开发时是 `target\debug\`）及其 `nvjpeg\` 子文件夹里找，运行时才加载。
- **淘汰的照片**：收尾时移到照片所在盘根目录的 `确定删除\`，保持原来的相对路径。应用不清空它。

## 排查

| 现象 | 原因 | 办法 |
| --- | --- | --- |
| 窗口正常，但始终没有自动标签 | 没用 `npm run app` 启动；或模型不在上面说的位置；或文件不完整 | 跑自检看模型三行；确认启动命令 |
| 编译中途 out of memory、`STATUS_NO_MEMORY`、`link.exe` 异常退出 | Windows 可提交内存不够（自检的 memory 一行） | 关掉占内存的程序；`$env:CARGO_BUILD_JOBS = '2'; npm run app`。页面文件改“系统管理”要由主人来做 |
| 编译时下载失败，报错里有 `ort`、`onnxruntime` 或 `download` | `ort` 这个依赖在编译时下载 ONNX Runtime 的预编译库 | 确认网络或代理后重跑 |
| `link.exe not found`、`linker 'link.exe' not found` | 没装 C++ build tools，或装了没重开终端 | 自检的 C++ 一行 |
| `npm run app` 报端口被占用 | 上一次的开发服务器还在 | 关掉之前那个终端里的进程，不要随便结束别的程序 |
| 窗口空白 | 没有 WebView2 运行库 | 自检的 WebView2 一行；Windows 10 需要装 Evergreen WebView2 Runtime |
| 个别照片一直没有分数 | 0 字节或损坏的 JPEG | 不是故障；告诉主人是哪些文件 |
| 一个拍摄里完全没有照片，或提示“N 个 RAW 缺少 JPEG” | 只拍了 RAW。应用只显示 JPEG，RAW 按同名配对跟随 | 告诉主人要拍 RAW+JPEG；不支持 HEIF |
| 后台 CPU 占满 | 缩略图和预览在 CPU 上解码 | 第 7 步；或等这一遍做完 |
| 源码一保存窗口就重启 | `tauri dev` 监视源码 | 应用开着的时候不要改 `src-tauri\` 和 `crates\` 下的文件 |

## 这台机器如果不是佳能

应用只在佳能 EOS R5 的照片上校准过。索尼、尼康的照片能导入、分组、检测主体；但读不到相机的对焦点（只认佳能的记录方式，见 `crates\core\src\afpoints.rs`），所以“对焦处锐度”这一项没有，判糊只靠另外两项。这是已知的差别，不是配置错误，不要试图“修好”。

如果主人愿意帮忙适配，最有用的是：一组连拍的原始 JPEG 5 到 10 张，加上判错的例子（截图和文件名）。交给主人去发，不要自己上传。

## 检查这个仓库本身

改动源码之后才需要：`npm run verify`（规则检查、类型检查、前端和 Rust 测试、clippy、格式）。只是安装和运行的话不用跑。
