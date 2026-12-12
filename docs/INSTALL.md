# 给朋友的安装说明

FrameScout 是 Windows 上的筛片工具，给连拍很多的人用（赛车、体育）。它只读相机的 JPEG，自动把连拍分组，在每组里标出“最佳 / 次佳 / 备选 / 淘汰”，判断主体糊不糊，再把淘汰的照片挪到一个文件夹里等你自己删。照片不出本机，应用运行时不联网。

现在还没有安装包，要从源码运行。大约要一小时，其中大半是等下载和编译。**如果你用 Claude Code、Codex 这类编程 agent，把 [AGENT-SETUP.md](AGENT-SETUP.md) 交给它，让它替你做**；下面是给人看的版本。

## 先看这几条，省得白装

1. **必须拍 RAW+JPEG**（或只拍 JPEG）。应用只看 JPEG，RAW 只是按文件名跟着 JPEG 一起走。只有 RAW、没有 JPEG 的照片不会显示。HEIF 也不支持。
2. **目前只在佳能 EOS R5 拍的 F1 照片上调过。** 索尼、尼康能用，但有差别，见下面“索尼和尼康”一节。
3. **需要一块像样的显卡。** 检测模型跑在显卡上（Windows 自带的 DirectML，不用装 CUDA）。在 RTX 5080 上每张约 0.14 秒；别的显卡没测过。
4. **要留出空间**：编译产物约 20 GB，模型 1.2 GB；缩略图和预览放在照片所在的盘上（`盘符:\FrameScoutCache`），8,000 张大约 5 GB。

## 安装

需要 Windows 11（Windows 10 没试过）。打开 PowerShell，一步一步来。

**1. 装三样工具**（已有的跳过）：

- Git：<https://git-scm.com>
- Node.js 20 或更新：<https://nodejs.org>
- Rust：<https://rustup.rs>。安装时它会提示装 “Visual Studio Build Tools” 的 C++ 部分，照它说的装，这个最大，要等一会儿。

装完**关掉再重新打开 PowerShell**，不然找不到新装的命令。

**2. 取代码，装依赖：**

```powershell
git clone https://github.com/wolassaaa/framescout.git
```

```powershell
cd framescout
```

```powershell
npm install
```

**3. 下载模型**（三个文件，共 1.2 GB，从模型作者发布的地方下，下完自动校验）：

```powershell
powershell -ExecutionPolicy Bypass -File scripts\get-models.ps1
```

连不上 huggingface.co 的话，加一个镜像地址再试。下面这个镜像我们自己没用过，但不管从哪下，下完都按同一个校验值核对，对不上就不会用：

```powershell
powershell -ExecutionPolicy Bypass -File scripts\get-models.ps1 -Mirror https://hf-mirror.com
```

中途断了就再运行一次，会接着下。

**4. 自检：**

```powershell
powershell -ExecutionPolicy Bypass -File scripts\setup-check.ps1
```

每行以 `OK`、`WARN`、`FAIL` 开头，`FAIL` 的下一行写着怎么修。没有 `FAIL` 就可以启动。

**5. 启动：**

```powershell
npm run app
```

第一次要编译，可能要十几分钟或更久，中间还会联网下载一次运行库。之后每次启动几十秒。窗口出来以后，点“导入文件夹”，选一个放照片的文件夹。

**6. 可选，N 卡加速：** 第一次启动成功后运行下面这条（需要装了 Python）。它让后台做缩略图时用显卡解码，CPU 空出来；不装也完全能用。

```powershell
powershell -ExecutionPolicy Bypass -File scripts\get-nvjpeg.ps1
```

## 第一次用

**先拿一个小文件夹的副本试**，比如复制两三百张到 `D:\试用`，别直接上整场比赛。

1. 导入后等一会儿：缩略图先出来，然后检测模型逐张看，标签陆续出现，界面上有进度。
2. 一组连拍叠成一格，角上是张数。按 `S` 展开光标所在的这一组，`Esc` 收起。
3. `P` 保留，`X` 淘汰，数字键打星，`Ctrl+Z` 撤销。窗口底部一直列着当前能用的键。
4. 筛选栏的“建议淘汰”一点，`Ctrl+A` 全选，`X`，一次标完；觉得太狠就先看“备选”。
5. `B` 是逐组看：每组预选好留哪几张，`Enter` 确认，不同意就改。
6. `F` 收尾：把标了淘汰的照片（连同 RAW）移到这块盘根目录的 `确定删除` 文件夹，保留的写好给 Lightroom 读的标记。收尾可以撤销。**应用永远不删照片**，`确定删除` 里的东西由你自己清空。

## 踩过的坑

| 现象 | 原因和办法 |
| --- | --- |
| 没有任何“最佳 / 淘汰”标签 | 模型没放对，或者用了 `npm run dev` / `tauri dev` 启动。必须用 `npm run app`；再跑一次自检看模型那三行。 |
| 编译到一半报内存不足（out of memory、`STATUS_NO_MEMORY`、链接器崩溃） | Windows 可提交的内存不够。关掉浏览器等大程序，然后用 `$env:CARGO_BUILD_JOBS = '2'; npm run app` 少开几个并行任务。再不行，把系统的页面文件改成“系统管理的大小”。 |
| 编译时卡在下载，或报 `ort` / onnxruntime 相关的下载错误 | 第一次编译要下载 ONNX Runtime 的运行库。检查网络或代理，重跑 `npm run app` 会接着来。 |
| 装完 Node 或 Rust，命令还是找不到 | 没重开 PowerShell。 |
| 窗口是空白的 | 缺 WebView2 运行库（Windows 11 自带；Windows 10 要去微软官网装 Evergreen WebView2 Runtime）。 |
| 某些照片一直没有分数 | 多半是 0 字节的坏文件（以前复制中断留下的）。应用读不了，会跳过，不是故障。 |
| C 盘变满 | 照片在固定硬盘上时，缓存放在那块盘的 `FrameScoutCache`；照片在存储卡或网络盘上时，缓存放在 C 盘的 `%LOCALAPPDATA%\com.framescout.app\cache`。想放别处，启动前设 `$env:FRAMESCOUT_CACHE = 'D:\FrameScoutCache'`。 |
| 后台把 CPU 吃满，电脑别的事干不了 | 没装 N 卡加速那两个库时，缩略图和预览全靠 CPU 解码。做第 6 步；或者等它做完，只有第一次打开一个拍摄时会这样。 |
| 格子下面的四位数和文件名对不上 | 那个数字是这张在这次拍摄里的顺序号，不是文件名。文件名按 `I` 看。 |
| 判“糊”判得不准 | 见下一节。把例子发回来。 |
| 改了源码后窗口自己重启 | `npm run app` 是开发模式，源码一变就重新编译。别在筛片时改代码。 |

## 索尼和尼康：和佳能不一样的地方

- **读不到相机的对焦点。** 佳能的 JPEG 里记着哪些对焦格合焦了，应用会专门测那一处清不清楚；索尼和尼康的记录方式不同，现在还没做。结果是少一项检查：“对焦处锐度”不显示，对焦框（`O`）只有模型找到的主体框。排名和判糊改用另外两项（模型看主体、主体边缘锐度），能用，但没有佳能上准。
- **判糊的几条线是照 R5 的照片定的**（4500 万像素、F1、多数隔着铁丝网）。别的机身、别的题材，可能偏严或偏松。
- **相机里 JPEG 请用最大尺寸。** 小尺寸 JPEG 没试过。
- **“像不像赛车”“隔没隔着铁丝网”这些判断是为赛车写的。** 拍人、拍别的运动时，主体能找到、连拍能分组，但建议会粗糙一些。
- 连拍分组的规则是“同一台相机、前后两张相隔不超过 1 秒”，和品牌无关。

## 想帮忙把它调准

最有用的是这三样，发给我就行：

1. 一组连拍的**原始 JPEG**（5 到 10 张，直接从卡上拷，不要经过微信压缩）。有了它才能给索尼、尼康做对焦点读取。
2. 判错的例子：截图，加上那张照片的文件名。“这张明明清楚却标了糊”“这张糊的标了最佳”都算。
3. 自检脚本的输出，如果装不上的话。
