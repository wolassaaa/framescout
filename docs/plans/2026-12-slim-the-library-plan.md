# 把 800 GB 的 F1 照片库筛完：实施计划（2026-12-06）

> 状态（2026-12-06 晚）：任务 0–5 已做完，审查里会影响真实筛库的几处也已修好（见 `docs/STATUS.md`）；任务 3 的两份重复报告已跑完，两个 `3.14` 文件夹共约 132 GB 可以移走。剩下任务 6，要你在真实窗口里用。
> 原状态：**待你确认**。方向是你在 2026-12-06 定的：只做电脑端，先在自己电脑上用，淘汰的照片移到“确定删除”文件夹，检测模型接进来试一次结果后尽快收尾。
> 给执行的代理：按任务顺序做，一次一个任务；用 `superpowers:subagent-driven-development` 或 `superpowers:executing-plans`。每个任务做完跑“全局约束”里的检查，并在 `docs/STATUS.md` 记一节。
> 标了“我的判断”的地方是我替你选的，可以推翻。

**目标：** 用 FrameScout 桌面应用把 `G:\f1` 的照片筛完，只留下要的，其余移进 `G:\确定删除\`，由你自己最后删除。

**做法：** 筛选单位从“一张”改成“一组连拍”。模型给每组排序并预选前几张，你按一个键确认，其余标为淘汰。收尾时淘汰的 JPEG、RAW、XMP 用同盘改名的方式移进“确定删除”，不占额外空间，可撤销。检测模型只做一件事：给组内排序。

**技术栈：** 现有的 Tauri 2、`framescout-core`（Rust）、React + TypeScript、SQLite；ONNX Runtime（`detector` 特性，DirectML）。不新增依赖。

**依据：** [docs/STATUS.md](../STATUS.md)、2026-12-06 的系统审查（结论见第 1 节）、你当天的决定。

## 1. 为什么这样做

审查的结论是：v2 做了三周，没有清完过一个真实拍摄；本机的库文件停在 11-17，里面 0 张照片。所以这份计划只有一个衡量标准：**G 盘上少了多少 GB**。

库的现状（2026-12-06 只读统计）：

| 文件夹 | JPEG | RAW | 合计 | 说明 |
| --- | ---: | ---: | ---: | --- |
| `3.13\100EOSR5` | 8,060 张 / 152.1 GB | 6,656 张 / 271.2 GB | 423.3 GB | 最大的一块 |
| `3.14\100EOSR5` | 1,412 张 / 32.9 GB | 100 张 / 4.6 GB | 37.5 GB | 数量和大小与 `3.15\100EOSR5` 完全一样 |
| `3.14\101EOSR5` | 2,164 张 / 38.3 GB | 2,164 张 / 47.2 GB | 85.5 GB | STATUS 记录它是 `3.15\101EOSR5` 的前 2,164 张 |
| `3.15\100EOSR5` | 1,412 张 / 32.9 GB | 100 张 / 4.6 GB | 37.5 GB | |
| `3.15\101EOSR5` | 5,902 张 / 111.3 GB | 5,902 张 / 140.9 GB | 252.2 GB | |
| `视频\Camera01` | — | — | 56.0 GB | 视频，不在这个应用的范围内 |
| 合计 | 18,979 张 | 14,932 张 | 892 GB | G 盘共 1,908 GB，空闲 481 GB |

从这张表和之前的测量能看出三件事：

1. **约 123 GB 是整文件夹重复**（`3.14` 的两个文件夹）。按内容核对后移走即可，不需要任何判断。
2. **靠找技术废片省不出空间。** 上次跑 5,244 张只建议淘汰 8 张。
3. **空间在连拍里。** 30 张/秒的连拍一组 15 到 80 张，去重后剩 15,374 张照片（约 713 GB）。每组留两三张，才是瘦身的来源。

## 2. 已定的事和我替你选的

| 事项 | 决定 | 谁定的 |
| --- | --- | --- |
| 平台 | 只做 Windows 桌面，不做手机和 iPad | 你 |
| 淘汰的照片去哪 | 同盘的一个文件夹，不走回收站 | 你 |
| 文件夹名字 | `确定删除`。移进去的都是你确认淘汰的；模型的建议不会自动移动任何文件，所以不叫“建议删除” | 我的判断 |
| 文件夹位置 | 盘的根目录，`G:\确定删除\`，里面保留原来的路径（`G:\确定删除\f1\3.13\100EOSR5\…`），这样不同文件夹的同名文件不会撞 | 我的判断 |
| 谁来最后删除 | 你自己在资源管理器里删。FrameScout 永远不删这个文件夹里的东西 | 沿用原规则 |
| 检测模型 | 默认用 OWLv2（已在本机，检查过的样张里每张都框在赛车上），YOLOX-S 留作备选；两个都只在你自己电脑上用 | 我的判断 |
| 公开发布 | 圣诞路线图里的公开仓库、发版、视频、宣传全部顺延，到库筛完再排 | 由“先在自己电脑上用”推出，请确认 |

## 3. 全局约束

- 筛选、浏览、分析期间源文件只读。照片旁边除了确认后的 XMP，不写任何东西。
- 永不永久删除。移动只在你确认一批之后发生，必须可撤销。存储卡（可移动盘，或盘根下有 `DCIM` 的路径）上不移动、不写入。
- 模型只建议。每条建议带理由，一个动作可以改回；人的决定永远优先。
- 浏览不等后台任务：翻图 95% 在 50 ms 以内（`npm run measure:flips`）。
- 模型许可只在分发时才是问题；这份计划不打包、不分发任何模型。
- 每个任务完成前：`npm run check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check`。动了 `detector` 特性的任务再加 `cargo test -p framescout-core --features detector -j 2` 和同特性的 clippy。
- 界面文字放 `src/strings.ts`，中文优先。
- 没有你的同意不提交、不推送、不下载模型、不在你的屏幕上弹出应用窗口。

## 4. 最容易出事的五种情况

每一条都要有测试，写在负责它的任务里。

1. **移到一半断电或硬盘掉线。** 一张照片的 JPEG 进了“确定删除”，RAW 还在原处。期望：这张照片已移的文件被搬回，或整张留在记录里可撤销，绝不出现记录之外的文件（任务 2）。
2. **“确定删除”里已经有同名文件**（撤销后又淘汰一次）。期望：不覆盖，新文件改名为 `名字 (2).JPG`，撤销仍能找回（任务 2）。
3. **再次导入文件夹时硬盘读不出某个子文件夹。** 期望：这次导入不删除任何照片记录，你的标记都在（任务 1）。
4. **把 `G:\` 或 `G:\确定删除` 当成拍摄导入。** 期望：扫描跳过名为 `确定删除` 的文件夹，里面的照片不会回到库里（任务 2）。
5. **模型文件不在，或没有可用的显卡。** 期望：应用照常能用，组内排序退回到“最清晰的格子”，界面说明这一点（任务 4）。

## 5. 文件分工

| 文件 | 负责什么 | 动作 |
| --- | --- | --- |
| `crates/core/src/holding.rs` | “确定删除”文件夹：路径规则、移入、移回 | 新建 |
| `crates/core/src/finish.rs` | 收尾按选项选回收站或“确定删除”；确认时带上计划 | 修改 |
| `crates/core/src/scan.rs` | 扫描报告读不出的目录；跳过“确定删除” | 修改 |
| `crates/core/src/library.rs` | 第 6、7 次迁移；扫描有错时不删记录；读连接 | 修改 |
| `crates/core/src/dupes.rs` | 两个文件夹之间按内容找完全相同的文件 | 新建 |
| `crates/core/examples/dupes_report.rs` | 只读的重复报告 | 新建 |
| `crates/core/src/analyze/subject.rs` | 一张照片的主体分析：检测、近看、评分卡，结果可存 | 新建（把 `examples/subject_scan.rs` 里的流程搬成库函数） |
| `src-tauri/src/lib.rs` | 命令改异步；每个拍摄一把收尾锁；主体分析任务 | 修改 |
| `src/components/BurstReview.tsx` | 按组筛的界面 | 新建 |
| `src/lib/burstReview.ts` | 每组预选几张、谁被预选的纯函数 | 新建 |
| `src/components/Loupe.tsx` | 真 1:1 放大；主体框 | 修改 |
| `src/components/Finish.tsx` | 目的地选择、进度、“确定删除”的大小和打开按钮 | 修改 |
| `AGENTS.md` | 不可违反的第二条改成新规则 | 修改 |

## 6. 任务

### 任务 0：把没提交的检测器代码保住

OWLv2、CLIP、评分卡的代码只存在于 `weekly-kpi-progress-9db580` 工作区的未提交文件里（`analyze/owl.rs`、`clip.rs`、`scorecard.rs`，`detect.rs` 和 `derive.rs` 的改动，`examples/subject_scan.rs`）。

- [ ] 确认那个工作区里已经没有任务在跑。
- [ ] 在那个工作区跑一遍全局约束里的检查（含 `--features detector`）。
- [ ] **你同意后**提交到 `claude/weekly-kpi-progress-9db580`，后面的任务都从这个提交往下做。

验收：`git status --short` 在那个工作区为空；`cargo test -p framescout-core --features detector -j 2` 通过。

### 任务 1：开始真用之前必须修的三处

**文件：** `src-tauri/src/lib.rs`、`crates/core/src/library.rs`、`crates/core/src/scan.rs`、`crates/core/src/finish.rs`、`src/App.tsx`、`src/api.ts`

**接口：**

- `scan::ScanResult` 增加 `pub unreadable: Vec<PathBuf>`：遍历时出错的目录或文件。
- `Library::import_folder` 在 `unreadable` 非空时不执行“删除不在文件夹里的照片”这一步，并把数量放进返回值的新字段 `unreadable: u32`。
- 一张已在别的拍摄里的照片不改 `shoot_id`（upsert 去掉 `shoot_id = excluded.shoot_id`）。
- `list_shoots`、`open_shoot`、`apply_marks`、`shoot_photos` 改成 `#[tauri::command(async)]`。
- `Library` 增加一个只读连接；`Library::photos` 用它，并在放开锁之后再检查缩略图是否存在。
- `AppState` 增加 `busy_shoots: Mutex<HashSet<String>>`；`finish_shoot`、`undo_finish`、卡导入对同一个拍摄互斥，被占用时返回错误码 `shoot-busy`。
- `finish_shoot` 的参数增加 `expected: { photoIds: string[], files: u32 }`；与确认时重新读到的不一致就什么都不做，返回 `plan-changed`。

**测试（先写，先看它失败）：**

- `reimport_with_unreadable_folder_keeps_every_mark`：两个子文件夹各 3 张，全部标记；让其中一个读不出来再导入；断言 6 张照片和标记都在，`unreadable == 1`。
- `importing_a_parent_folder_does_not_take_photos_from_a_child_shoot`：先导入子文件夹，再导入父文件夹；断言子拍摄的照片数不变。
- `photos_can_be_read_while_a_write_transaction_is_open`：一个线程持有写事务，另一个线程调用 `photos`，断言 1 秒内返回。
- `finish_refuses_when_the_plan_changed`：出计划后把一张“淘汰”改回“未标”，带着旧的 `expected` 调用；断言没有文件移动，返回 `plan-changed`。
- Vitest `failed save restores the last saved marks`：保存 A 失败、保存 B 成功之后，界面上的标记等于 B。

验收：上面五个测试通过；`npm run measure:flips` 仍然达标。

### 任务 2：“确定删除”文件夹

**文件：** 新建 `crates/core/src/holding.rs`；修改 `finish.rs`、`scan.rs`、`library.rs`（迁移 6）、`src-tauri/src/lib.rs`、`src/components/Finish.tsx`、`src/strings.ts`、`AGENTS.md`

**接口：**

```rust
// crates/core/src/holding.rs
pub const HOLDING_DIR: &str = "确定删除";

/// `G:\f1\3.13\100EOSR5\A.JPG` -> `G:\确定删除\f1\3.13\100EOSR5\A.JPG`
pub fn holding_path(volume_root: &Path, original: &Path) -> Option<PathBuf>;

/// 路径里有一段是 `确定删除`。
pub fn in_holding(path: &Path) -> bool;

pub struct HoldingFolder;
impl RecycleBin for HoldingFolder { /* volume, recycle, restore */ }
```

- `HoldingFolder::recycle` 对每个文件：建好目标目录，用“目标已存在就失败”的改名移过去（把 `ingest.rs` 的 `rename_new` 提成 `pub(crate)` 共用）；目标被占用时依次试 `名字 (2)`、`名字 (3)`…。成功返回 `RecycleOutcome::Recycled { bin_path }`，`bin_path` 是实际落点。只做同盘改名，从不复制。
- `HoldingFolder::restore`：改名回原处；原处被占用返回 `Occupied`，文件已不在“确定删除”里返回 `Gone`。
- `HoldingFolder::volume`：盘的种类照实返回；`bin_disabled: false`，`bin_capacity: None`，`bin_used: 0`，所以容量检查不再拦。存储卡和网络盘照旧拒绝。
- `FinishOptions` 增加 `destination: Destination`，`enum Destination { Holding, RecycleBin }`，默认 `Holding`。
- 迁移 6：`ALTER TABLE finish_batches ADD COLUMN destination TEXT NOT NULL DEFAULT 'bin';`。撤销按记录下来的目的地选实现。
- `scan_folder` 跳过名为 `确定删除` 的目录（任何层级）。
- 收尾页：目的地两选一（默认“移到 确定删除”）；一行显示 `G:\确定删除` 现在的大小和“在资源管理器中打开”；移动时显示“已移 n / 共 m 张”。
- `AGENTS.md` 不可违反的第二条改为：

  > Never permanently delete. Removing rejects means moving the JPEG, its RAW and its sidecar, only after the user confirms a batch, to the holding folder `确定删除` at the root of the same volume (or to the Windows Recycle Bin when the user picks it). The move must be undoable. FrameScout never deletes anything inside the holding folder; the user empties it. Never delete or modify files on a memory card.

**测试：**

- `holding_path_keeps_the_path_under_the_volume_root`：上面那个例子逐字断言。
- `a_rejected_photo_moves_whole_and_comes_back_whole`：JPEG、CR3、`.xmp` 三个文件移入后原处都不在；撤销后三个文件字节相同地回到原处。
- `an_occupied_place_in_the_holding_folder_is_not_replaced`：目标处先放一个同名文件；断言它的字节没变，新文件叫 `A (2).JPG`，撤销能找回。
- `a_half_moved_photo_is_brought_back`：让第二个文件的改名失败；断言第一个文件回到原处，报告里这张照片算“未处理”。
- `scan_skips_the_holding_folder`：`root\确定删除\x\A.JPG` 不出现在扫描结果里。
- `a_card_is_refused`：`DCIM` 下的照片返回 `Refusal::RemovableMedia`，什么都没动。
- `a_run_larger_than_the_recycle_bin_goes_through`：200 GB 的假体积，`Destination::Holding` 的计划里 `recycle_refused == None`。

验收：七个测试通过；在 `D:` 上用一个拍摄的副本手动走一遍（任务 6 的清单第 1 条）。

### 任务 3：找出整文件夹的重复

**文件：** 新建 `crates/core/src/dupes.rs`、`crates/core/examples/dupes_report.rs`

**接口：**

```rust
pub struct FolderMatch {
    pub in_both: Vec<(PathBuf, PathBuf)>, // (a 里的文件, b 里内容相同的文件)
    pub only_in_a: Vec<PathBuf>,
    pub differs: Vec<PathBuf>,            // 同名但内容不同
}
/// 先比大小，大小相同再比 BLAKE3。两边都只读。
pub fn match_folders(a: &Path, b: &Path) -> io::Result<FolderMatch>;
```

`cargo run --release -p framescout-core --example dupes_report -- <a> <b>` 打印三个数字，并在应用数据目录写一份 TSV 清单。

**测试：** `identical_files_match_by_content_not_by_name`（同内容不同名算相同；同名同大小但内容不同进 `differs`）；`both_folders_are_unchanged`（前后文件的大小和修改时间不变）。

**用法（你来做，两条命令）：**

```powershell
cargo run --release -p framescout-core --example dupes_report -- "G:\f1\3.14\100EOSR5" "G:\f1\3.15\100EOSR5"
```

```powershell
cargo run --release -p framescout-core --example dupes_report -- "G:\f1\3.14\101EOSR5" "G:\f1\3.15\101EOSR5"
```

只有报告显示 `only_in_a = 0` 且 `differs = 0`，才在资源管理器里把整个 `3.14` 那个文件夹拖进 `G:\确定删除\f1\3.14\`。只有两个文件夹，所以不为这一步做界面。

验收：两份报告；预期腾出约 123 GB（以报告为准）。

### 任务 4：把检测模型接进应用，然后收尾

**文件：** 新建 `crates/core/src/analyze/subject.rs`；修改 `library.rs`（迁移 7）、`src-tauri/src/lib.rs`、`src/api.ts`、`src/components/Loupe.tsx`、`src/components/Inspector.tsx`

**接口：**

```rust
// crates/core/src/analyze/subject.rs（只在 detector 特性下编译）
pub const SUBJECT_VERSION: u32 = 1;

pub struct Subject {
    pub category: Category,          // car / people / crowd / scene
    pub score: u8,                   // 0–100
    pub box_: Option<[f32; 4]>,      // 占画面的比例：x, y, w, h
    pub parts: Vec<Scored>,          // 每一项的得分和扣分，就是理由
}

pub enum Finder { Owl(Owl), Yolo(Detector) }
impl Finder { pub fn load(model: &Path) -> Result<Self>; }

/// 读源 JPEG 一次：1600 px 上检测，4096 px 上近看主体，出评分卡。
pub fn analyse(finder: &Finder, jpeg: &Path, exposure_time: Option<f64>) -> Result<Subject>;
```

- 迁移 7：表 `subjects(photo_id PRIMARY KEY REFERENCES photos ON DELETE CASCADE, derive_key, version, model, category, score, box_x, box_y, box_w, box_h, parts TEXT)`，`parts` 是 JSON。
- 模型路径：环境变量 `FRAMESCOUT_MODEL`，没有就找应用数据目录下的 `models\owlv2\model.onnx`，再没有就找 `models\yolox_s.onnx`。都没有时不启动分析任务，`open_shoot` 的返回里 `subjectModel: null`。
- 后台任务：缓存任务跑完后，对没有当前版本结果的照片逐张分析；一次只有一个检测调用；换拍摄或开始收尾时在两张之间停下；每张发一个 `subject` 事件。
- 组内排序：有 `subjects` 结果用 `score`，没有就用现在的 `peak`。
- 界面：单张视图按 `O` 开关主体框；信息面板显示类别、总分和每一项的横条。

**测试：** `subject_results_are_stored_once_per_version`（同一 `derive_key` 和版本不重复分析）；`without_a_model_the_app_still_opens_a_shoot`（`subjectModel` 为空，照片正常列出）；`burst_order_falls_back_to_peak`（Vitest，没有分数的组按 `peak` 排）。

**收尾的标准（定下来就不再调）：**

1. 在 `3.15\100EOSR5`（1,412 张）上跑完分析，记下总用时。
2. 你用任务 5 的界面筛完这个文件夹。
3. 统计“你没有改动就确认的组”占比。**达到 80% 就冻结。**
4. 没到 80%：用你这次的决定拟合一次评分卡的权重（`learn.rs` 已有），重新统计一次，然后无论结果如何都冻结，把数字记进 STATUS。
5. 冻结之后到库筛完之前不做：CLIP、新的检测模型、nvJPEG 打包、wgpu 通道。

### 任务 5：按组筛

**文件：** 新建 `src/components/BurstReview.tsx`、`src/lib/burstReview.ts`、`src/lib/burstReview.test.ts`；修改 `src/App.tsx`、`src/components/Loupe.tsx`、`src/strings.ts`、`src-tauri/src/lib.rs`（放行源文件的只读访问）

**接口：**

```ts
// src/lib/burstReview.ts
/** 一组里默认留几张：1–5 张留 1，6–20 张留 2，更多留 3。 */
export function defaultKeep(size: number): number;
/** 按分数从高到低；分数相同按拍摄顺序。 */
export function ranked(burst: Photo[], scores: Map<string, number>): Photo[];
/** 确认一组时要写的标记：前 keep 张加上手动留的为保留，其余为淘汰；手动改过的以手动为准。 */
export function confirmBurst(order: Photo[], keep: number, manual: Map<string, "keep" | "reject">): MarkEdit[];
```

**按键（进入：网格里按 `B`）：**

| 键 | 作用 |
| --- | --- |
| `Enter` | 确认这一组（预选的留下，其余淘汰），跳到下一组；一次撤销可以整组改回 |
| `[` / `]` | 这一组少留一张 / 多留一张 |
| `←` `→` | 在组内移动 |
| `P` / `X` | 把当前这张改成留 / 淘汰 |
| `Tab` | 这一组先不定，跳到下一组 |
| `Z` | 真 1:1：直接加载源 JPEG（只读），停在主体框的位置 |
| `Esc` | 回到网格 |

- 画面：左边是当前这张（有主体框时默认放大到主体），右边是这一组按分数排好的小图，每张带分数和“留”的标记；顶上显示“第 n 组 / 共 m 组”和已确认的组数。
- 单张的照片（一组只有 1 张）也算一组，默认留。
- `Z` 的 1:1 也用在单张视图，替换现在按 2,560 px 预览放大的做法。

**测试（Vitest）：** `defaultKeep` 在 1、5、6、20、21 上分别是 1、1、2、2、3；`confirmBurst` 在 10 张留 2 张时给出 2 个保留 8 个淘汰；手动把第 9 张改成留之后是 3 个保留 7 个淘汰；确认一组再撤销，标记回到确认之前。

验收：`npm run measure:flips` 仍然达标；下面的清单。

### 任务 6：你来用，我来修

这一步只有你能做。每个文件夹的顺序都一样：导入 → 等分析跑完 → `B` 按组筛 → `F` 收尾到“确定删除”→ 看一眼文件夹 → 没问题再进下一个。

| 顺序 | 文件夹 | 照片 | 现在的大小 | 目的 |
| --- | --- | ---: | ---: | --- |
| 1 | 一个拍摄的副本，放在 `D:` | 200 张左右 | — | 清单第 1 条：确认移入和撤销在真实窗口里是对的 |
| 2 | `3.15\100EOSR5` | 1,412 | 37.5 GB | 第一次真用；产生模型收尾需要的数字 |
| 3 | `3.15\101EOSR5` | 5,902 | 252.2 GB | |
| 4 | `3.13\100EOSR5` | 8,060 | 423.3 GB | 最大的一块，放最后，这时工具已经磨过两轮 |

清单（第 1 条约十分钟）：

1. `npm run app`，导入 `D:` 上的副本，淘汰十几张，按 `F` 确认。到 `D:\确定删除\…` 里看：JPEG、RAW、`.xmp` 都在，原文件夹里它们不在了，保留的照片大小和修改时间没变。回到应用里撤销：文件都回到原处。
2. 每筛完一个文件夹，记三个数：用了多久、留了多少张、G 盘空出多少 GB。
3. 用的时候觉得别扭的地方直接告诉我，一句话就行。

你确认 `G:\确定删除` 里的东西不要了，自己在资源管理器里删（`Shift+Delete`，这么大的文件夹进不了回收站）。**删之前这些文件都还能撤销回去。**

## 7. 排期（我的估计）

| 日期 | 我做 | 你做 | 到这一步的结果 |
| --- | --- | --- | --- |
| 12-07 | 任务 0、任务 3 | 同意提交；跑两条重复报告，拖走两个文件夹 | 约 −123 GB |
| 12-07 – 12-09 | 任务 1、任务 2 | 清单第 1 条 | 收尾可以真用了 |
| 12-10 – 12-12 | 任务 4、任务 5 | — | 按组筛可以用了 |
| 12-13 – 12-14 | 修你提的问题 | 筛 `3.15\100EOSR5`；看模型收尾的数字 | 模型冻结 |
| 12-15 – 12-20 | 修你提的问题 | 筛 `3.15\101EOSR5` 和 `3.13\100EOSR5` | 库筛完 |

你这边的工作量我估不准：去重后 15,374 张，如果平均一组 10 张，就是 1,500 组左右，每组几秒钟的话是两三个小时的纯判断，分几天做。真实数字筛完第一个文件夹就知道了。

最后剩多少 GB 也取决于你每组留几张，我不替你承诺一个数字。

## 8. 这份计划不做的事

手机和 iPad；macOS；公开发布、安装包签名、视频和宣传；人物库；云端通道；标签和跨拍摄搜索；CLIP 质量分；把研究代码拆成单独的 crate（库筛完再整理）；视频文件（`视频\Camera01` 的 56.0 GB 请自己处理）。

## 9. 需要你定的四件事

1. 文件夹叫 `确定删除`、放在盘的根目录，可以吗？
2. 默认用 OWLv2 而不是 YOLOX，可以吗？（OWLv2 约 130 ms 一张，1.5 万张约 35 分钟；YOLOX 约 50 ms 一张，但有时会选中背景里的普通汽车。）
3. 公开发布顺延到库筛完之后，可以吗？
4. 任务做完后，要不要允许我自己启动应用窗口做一遍自动检查？不允许的话，每一步都靠你按清单看。
