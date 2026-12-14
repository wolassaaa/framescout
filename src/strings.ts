/** Where rejects go, as it reads after "移到" and "在". */
const finishPlace = { holding: "“确定删除”文件夹", "recycle-bin": "回收站" } as const;

/** All interface copy in one place (Chinese first; English can be added later). */
export const t = {
  appName: "FrameScout",
  tagline: "插卡、导入、开始筛。原片只读，绝不改动。",
  importFolder: "导入文件夹",
  importing: "正在读取…",
  dropHint: "也可以把文件夹直接拖进窗口",
  dropNow: "松手即可导入",
  library: "全部拍摄",
  libraryStats: (shoots: number, photos: number) => `${shoots} 次拍摄 · ${photos.toLocaleString()} 张`,
  noShootsTitle: "还没有任何拍摄",
  noShootsBody: "选择一个文件夹开始，例如存储卡里的 DCIM，或你存照片的目录。FrameScout 用相机同时拍出的 JPEG 来显示，RAW 会自动配对。",
  photos: (count: number) => `${count.toLocaleString()} 张`,
  rawPaired: (count: number) => `${count.toLocaleString()} 张带 RAW`,
  rawOnlySkipped: (count: number) => `${count.toLocaleString()} 个 RAW 缺少 JPEG，未导入`,
  cacheProgress: (done: number, total: number) => `准备照片 ${done.toLocaleString()} / ${total.toLocaleString()}`,
  grid: "宫格",
  loupe: "单张",
  emptyShootTitle: "这个文件夹里没有 JPEG",
  emptyShootBody: "FrameScout 用相机同时拍出的 JPEG 来显示和筛选，RAW 会自动跟着 JPEG 配对。",
  demoBadge: "演示数据",
  demo: {
    noCards: "演示模式不能从存储卡导入，请在桌面程序中使用。",
    noImport: "演示模式不能导入，请在桌面程序中使用。",
    noExport: "演示模式不能导出，请在桌面程序中使用。",
    model: "演示"
  },
  thumbSize: "缩略图大小",
  plus: "＋",
  labelled: (label: string, value: string) => `${label}：${value}`,
  listJoin: "；",
  notInDesktop: "请在 FrameScout 桌面程序中打开（npm run app）。",
  inspector: {
    title: "照片信息",
    raw: "RAW",
    noRaw: "只有 JPEG",
    captured: "拍摄时间",
    camera: "相机",
    lens: "镜头",
    exposure: "曝光",
    dimensions: "尺寸",
    size: "文件大小",
    folder: "位置"
  },
  flips: {
    title: "翻图响应",
    none: "在单张视图里用方向键翻几张，这里会显示从按键到新照片出现的时间。",
    p95: (ms: number) => `95% 在 ${ms.toLocaleString()} ms 内`,
    spread: (median: number, slowest: number) => `中位 ${median.toLocaleString()} ms · 最慢 ${slowest.toLocaleString()} ms`,
    share: (shown: number, within: number, target: number) =>
      `共 ${shown.toLocaleString()} 次，${(Math.floor(within * 1000) / 10).toLocaleString()}% 不超过 ${target} ms`,
    asides: (standins: number, overtaken: number) =>
      [
        standins > 0 && `${standins.toLocaleString()} 次先显示了小图`,
        overtaken > 0 && `${overtaken.toLocaleString()} 次还没显示就翻到了下一张`
      ]
        .filter(Boolean)
        .join("，"),
    reset: "清零"
  },
  keys: {
    browse: "翻看",
    grid: "宫格",
    loupe: "单张",
    zoom: "原图 1:1",
    review: "按组筛",
    subject: "主体框和对焦框",
    info: "信息",
    back: "返回",
    help: "快捷键",
    keep: "保留",
    reject: "淘汰",
    unflag: "取消",
    stars: "星级",
    colors: "色标",
    compare: "比较",
    stack: "展开 / 收起这组连拍",
    stackAll: "全部叠放 / 摊开",
    strip: "连拍条",
    readings: "评分明细",
    undo: "撤销",
    finish: "收尾",
    export: "导出一份"
  },
  marks: {
    kept: "保留",
    rejected: "淘汰",
    colors: { red: "红", yellow: "黄", green: "绿", blue: "蓝", purple: "紫" } as Record<string, string>
  },
  filters: {
    all: "全部",
    unflagged: "未标",
    kept: "保留",
    rejected: "淘汰",
    stars: "星级不低于",
    color: "色标",
    anyCamera: "所有相机",
    anyLens: "所有镜头",
    shutter: { all: "所有快门", fast: "高速 ≤1/1000", mid: "1/1000–1/250", slow: "慢门 >1/250（追焦）" },
    iso: { all: "所有 ISO", low: "ISO ≤400", mid: "ISO 400–1600", high: "ISO >1600" },
    // No counts on these: the one count of frames to drop is the ranking's tab (`pick.drop`).
    quality: {
      all: "清晰度：全部",
      "hide-reject": "隐藏建议淘汰的",
      review: "只看存疑的",
      reject: "只看建议淘汰的"
    },
    pickTitle: "按评分给每张打的建议标签。只是建议：筛出来后按 P / X 才算数，Ctrl+A 可全选当前看到的。带“？”的是建议留、但清不清楚拿不准的（偏软，或模型分不清），“其中拿不准”把它们筛出来给你看一眼。“备选”本身清楚、主体完好，只是同组已经留了更好的：不算在“建议淘汰”里，要不要一起淘汰由你定。",
    pick: {
      all: "建议：全部",
      best: "最佳",
      second: "次佳",
      unsure: "其中拿不准",
      spare: "备选",
      drop: "建议淘汰",
      blurred: "其中糊的"
    },
    order: { time: "按时间", "soft-first": "最糊的在前", "sharp-first": "最清晰的在前" },
    stack: "叠放连拍",
    topBefore: "最好的",
    topAfter: "张",
    topAll: "全部",
    topTitle:
      "只看当前筛选结果里最好的 N 张，N 你自己填（发朋友圈填 9，想多留就填 90）。先取各组连拍的“最佳”：有车或人的排在空镜前面，车和人各按清不清楚和主体评分排、按比例取；不够再取次佳、备选；建议淘汰的和你淘汰过的不会进来。空着就是全部。筛出来后 Ctrl+A 全选，再打星或按 P 保留。",
    autoAdvance: "标记后下一张",
    reset: "清除筛选",
    showing: (shown: number, total: number) => `${shown.toLocaleString()} / ${total.toLocaleString()}`,
    nothingTitle: "没有符合筛选的照片",
    nothingBody: "换个条件，或清除筛选。"
  },
  collections: {
    button: (count: number) => `合集 ${count}`,
    title:
      "按车的外观自动归的组：长得像的车在一组，不认车队也不认车号。只是筛选，不改任何标记；点一组只看它，再点一次看全部。点开一组后可以给它起名。同一种车常会分成几组：给它们起同一个名字，就合成一组。",
    count: (count: number) => `这一组 ${count.toLocaleString()} 张`,
    named: (name: string, count: number) => `${name}，${count.toLocaleString()} 张`,
    nameLabel: "这一组叫",
    namePlaceholder: "起个名字，例如 梅赛德斯",
    nameTitle: "回车保存。和另一组起同一个名字，两组就合成一组；清空名字再回车，就恢复成自动归的组。",
    nameFailed: "名字没有存上",
    sameAs: "或者和这组是同一种车：",
    looksLike: "看着最像：",
    offeredTitle: (name: string) =>
      `这一组的外观最像“${name}”那一组。点一下就也叫“${name}”，和它合成一组；点错了，清空名字再回车就分开。`,
    hint: (name: string) => `像 ${name}？`,
    hintTitle: (name: string) => `还没起名。外观最像你起名为“${name}”的那一组，只是提示：点开它再决定。`,
    countAlike: (count: number, name: string) => `这一组 ${count.toLocaleString()} 张，看着像“${name}”`,
    sameAsTitle: (name: string) => `把这一组也叫“${name}”，和它合成一组`,
    none: "还没有合集：检测模型看过这个拍摄的车之后，这里会按车的外观归好组。"
  },
  selection: (count: number) => `已选 ${count.toLocaleString()} 张`,
  clearSelection: "取消选择",
  undone: (count: number) => `已撤销 ${count.toLocaleString()} 张的标记`,
  redone: (count: number) => `已重做 ${count.toLocaleString()} 张的标记`,
  unreadable: (count: number) =>
    `有 ${count.toLocaleString()} 处读不出来（文件夹或照片）。这次导入没有移除任何照片记录，你的标记都在；硬盘接好后再导入一次。`,
  importRefused: {
    "holding-folder": "这是“确定删除”文件夹，里面是你淘汰后移走的照片，不能作为拍摄导入。",
    "shoot-busy": "正在收尾、撤销或导入存储卡，等它结束后再导入这个文件夹。"
  } as Record<string, string>,
  nothingToUndo: "没有可撤销的操作",
  nothingToRedo: "没有可重做的操作",
  markedCover: (fileName: string, what: string, stack: number) =>
    `${fileName}：${what}（只标了封面这一张，这组另外 ${(stack - 1).toLocaleString()} 张没动）`,
  marked: (count: number, what: string, spared = 0) =>
    `${count.toLocaleString()} 张：${what}` +
    (spared > 0 ? `。另有 ${spared.toLocaleString()} 张打了星或色标，没有淘汰，要淘汰就单张按 X` : ""),
  compare: {
    title: "比较",
    needMore: "这张不在连拍里。先用 Ctrl/Shift 点选 2 张以上再比较。",
    position: (index: number, total: number) => `${index} / ${total}`,
    burst: (size: number) => `连拍 ${size} 张`,
    selected: (size: number) => `选中 ${size} 张`
  },
  export: {
    open: "导出",
    title: "导出一份",
    intro: "把选好的照片另外复制一份到你指定的文件夹，方便发图或交片。原片不动、不改名；文件夹里已有的文件不会被覆盖。",
    scope: "导出哪些",
    scopes: {
      selected: "选中的",
      starred: "打了星的",
      kept: "标了保留的",
      shown: "当前筛选显示的"
    } as Record<string, string>,
    count: (count: number) => `${count.toLocaleString()} 张`,
    withRaw: "连同 RAW 一起复制",
    counting: "正在清点…",
    plan: (photos: number, jpeg: string) => `${photos.toLocaleString()} 张 JPEG，共 ${jpeg}`,
    planRaw: (raws: number, raw: string) => `；RAW ${raws.toLocaleString()} 个，共 ${raw}`,
    planNoRaw: "；这些照片没有 RAW",
    missing: (count: number) => `有 ${count.toLocaleString()} 张的原文件找不到（硬盘没接上，或已经移走），不会导出。`,
    nothing: "这个范围里没有照片。先打星、标保留或选中几张。",
    choose: "选文件夹并导出",
    cancel: "取消",
    running: "正在复制，每个文件写完都会校验…",
    progress: (done: number, total: number) => `${done.toLocaleString()} / ${total.toLocaleString()} 张`,
    stop: "停止",
    stopping: "正在停下…",
    doneTitle: "导出完成",
    stoppedTitle: "导出已停止",
    done: (photos: number, files: number, size: string) =>
      `已导出 ${photos.toLocaleString()} 张：新复制 ${files.toLocaleString()} 个文件，共 ${size}。`,
    alreadyThere: (files: number) => `${files.toLocaleString()} 个文件在文件夹里已经有一模一样的，没有重复复制。`,
    renamed: (photos: number) =>
      `${photos.toLocaleString()} 张和文件夹里另一张照片重名（比如两张卡上都有同一个文件名），复制时在名字后面加了 (2)。`,
    stopped: "你中途停止了，已复制的都留在文件夹里；再导出一次会从没复制的接着来。",
    dest: (path: string) => `文件夹：${path}`,
    failedFiles: (count: number) => `${count.toLocaleString()} 个文件没有复制：`,
    more: (count: number) => `还有 ${count.toLocaleString()} 个`,
    reasons: {
      missing: "原文件找不到",
      "verify-failed": "复制后校验不一致，已丢弃这份副本",
      "no-free-name": "文件夹里同名的文件太多"
    } as Record<string, string>,
    refused: {
      "no-space": "目标盘的剩余空间不够放下这些照片，一张都没有复制。换个盘，或少导出一些。",
      "shoot-busy": "正在收尾或撤销，等它结束后再导出。"
    } as Record<string, string>,
    failed: "导出没有完成",
    close: "完成"
  },
  finish: {
    open: "收尾",
    title: "收尾",
    loading: "正在清点…",
    kept: "保留",
    rejected: "淘汰",
    unflagged: "未标",
    size: (size: string) => `共 ${size}`,
    recycle: (photos: number, destination: "holding" | "recycle-bin") =>
      `把淘汰的 ${photos.toLocaleString()} 张移到${finishPlace[destination]}`,
    recycleDetail: (files: number, destination: "holding" | "recycle-bin") =>
      destination === "holding"
        ? `JPEG、RAW 和 XMP 一起移动，共 ${files.toLocaleString()} 个文件，保留原来的文件夹结构。只在同一个盘里换位置：不复制，不占额外空间。执行后可以撤销；FrameScout 不删除里面的文件，确认不要了由你自己删，空间才腾出来。`
        : `JPEG、RAW 和 XMP 一起移动，共 ${files.toLocaleString()} 个文件。不会永久删除：执行后可以撤销，也可以在回收站里还原。`,
    destination: "移到哪里",
    toHolding: "“确定删除”文件夹（推荐）",
    toBin: "Windows 回收站",
    destinationHint: "回收站有容量上限，放满会把最早的文件永久删除；整理几百 GB 的照片请用“确定删除”文件夹。",
    useHolding: "改用“确定删除”文件夹就不受回收站容量限制。",
    held: (path: string, files: number, size: string) =>
      files > 0 ? `${path} 里现在有 ${files.toLocaleString()} 个文件，共 ${size}` : `${path} 现在是空的`,
    heldCounting: "正在清点“确定删除”文件夹…",
    openHeld: "打开文件夹",
    progress: (done: number, total: number) => `已移 ${done.toLocaleString()} / 共 ${total.toLocaleString()} 张`,
    recycleNone: "没有标为淘汰的照片。",
    missing: (count: number) => `${count.toLocaleString()} 张淘汰的照片已不在文件夹里，会跳过。`,
    sidecars: (photos: number) => `给 ${photos.toLocaleString()} 张写入 XMP（星级、色标、保留标记）`,
    sidecarsMerge: (existing: number) =>
      `其中 ${existing.toLocaleString()} 张已有 XMP：只改这三项，关键词、修图设置和其他内容原样保留。`,
    sidecarsNew: "在 RAW 旁新建 .xmp 文件。JPEG 和 RAW 本身不改。",
    sidecarsNone: "没有需要写入的星级、色标或保留标记。",
    jpegOnly: (count: number) =>
      `${count.toLocaleString()} 张只有 JPEG、没有 RAW：Lightroom 不读取 JPEG 旁的 XMP，所以不写入，标记只留在 FrameScout 里。`,
    labelNames: "色标名称",
    labelChinese: "红色 / 黄色 / 绿色",
    labelEnglish: "Red / Yellow / Green",
    labelHint: "要和 Lightroom 当前色标集里的名称一致，颜色才会显示。",
    refused: {
      "removable-media": "这些照片在存储卡或可移动盘上。FrameScout 不改动卡上的文件，请先把照片复制到电脑硬盘再收尾。",
      network: "这些照片在网络盘上。FrameScout 不在网络盘上移动文件，这一项已停用。请先把照片复制到电脑硬盘再收尾。",
      "no-recycle-bin": "这些照片所在的盘没有回收站。为了不变成永久删除，这一项已停用。",
      "bin-disabled": "这个盘的回收站设成了“不将文件移到回收站，立即删除”。请先在回收站属性里改回来，再回到这里。",
      "too-large": "有文件超过了这个盘回收站的容量上限。请在回收站属性里调大容量，再回到这里。",
      "bin-full":
        "淘汰的照片加起来超过了这个盘回收站剩下的空间。回收站放满时，Windows 会把最早放进去的文件永久删除，所以这一项已停用。请在回收站属性里调大容量，或者先清空回收站，再回到这里。",
      unsupported: "只有 Windows 上才能移入回收站。"
    } as Record<string, string>,
    confirm: "确认执行",
    cancel: "取消",
    close: "完成",
    nothing: "现在没有可以执行的操作。",
    running: "正在执行，请稍候…",
    undoing: "正在撤销…",
    last: (photos: number, sidecars: number, destination: "holding" | "recycle-bin") =>
      `上次收尾：${photos.toLocaleString()} 张在${finishPlace[destination]}，写入了 ${sidecars.toLocaleString()} 个 XMP`,
    undoLast: "撤销上次收尾",
    doneTitle: "已完成",
    recycled: (photos: number, files: number, size: string, destination: "holding" | "recycle-bin") =>
      `已移到${finishPlace[destination]} ${photos.toLocaleString()} 张（${files.toLocaleString()} 个文件，${size}）`,
    written: (created: number, merged: number) =>
      `已写入 XMP：新建 ${created.toLocaleString()} 个，合并 ${merged.toLocaleString()} 个`,
    unchanged: (count: number) => `${count.toLocaleString()} 个 XMP 内容已经一致，没有改动`,
    nothingDone: "没有文件被改动。",
    skipped: (count: number) => `${count.toLocaleString()} 张淘汰的照片没有处理，仍在原处。`,
    failedPhotos: (count: number) => `${count.toLocaleString()} 张没能移走，整张保持原样：`,
    failedSidecars: (count: number) => `${count.toLocaleString()} 个 XMP 没有写入，原文件未改动：`,
    lost: (count: number) => `有 ${count.toLocaleString()} 个文件既不在原位置、也没有移动记录，请立刻检查：`,
    undo: "撤销这次收尾",
    undoneTitle: "已撤销",
    restored: (photos: number, files: number) =>
      `已放回原位置 ${photos.toLocaleString()} 张（${files.toLocaleString()} 个文件）`,
    reverted: (count: number) => `已恢复 ${count.toLocaleString()} 个 XMP`,
    notRestored: (count: number) => `${count.toLocaleString()} 个文件没有还原：`,
    sidecarsKept: (count: number) => `${count.toLocaleString()} 个 XMP 保持不动：`,
    undoIncomplete: "处理完上面的问题后，可以再撤销一次，把剩下的部分还原。",
    retryUndo: "再撤销一次",
    more: (count: number) => `……还有 ${count.toLocaleString()} 项`,
    reasons: {
      missing: "已不在文件夹里",
      occupied: "原位置已有同名文件，没有放回，仍在移去的地方",
      gone: "已不在移去的地方（可能被清空或删掉了）",
      changed: "写入后被其他程序改过，保持不动",
      unreachable: "所在的盘现在没有连接，接上后再撤销一次",
      unreadable: "现在读不了（可能被其他程序占用），稍后再撤销一次",
      damaged: "写入被打断，文件可能不完整；撤销这次收尾可以把它恢复原样",
      encoding: "不是 UTF-8 文本",
      malformed: "不是有效的 XML",
      "not-xmp": "不含 XMP 数据",
      unsupported: "结构特殊，无法安全合并",
      "no-recycle-bin": "所在的盘没有回收站，留在原处",
      "not-moved": "没能移走，留在原处"
    } as Record<string, string>,
    failed: "收尾没有完成",
    planChanged: "照片或标记在你确认之后变了，什么都没有动。请关闭后重新打开收尾，再看一遍数量。",
    busy: "正在导入存储卡，或另一次收尾还没结束，什么都没有动。等它结束后再试。"
  },
  importCard: "从存储卡导入",
  card: {
    plugged: "已插入的存储卡",
    importThis: "导入",
    title: "从存储卡导入",
    summary: (photos: number, size: string) => `${photos.toLocaleString()} 张照片 · ${size}`,
    rawOnly: (count: number) => `另有 ${count.toLocaleString()} 个没有 JPEG 的 RAW：一起拷贝，但不显示。`,
    others: (count: number) => `${count.toLocaleString()} 个视频和相机自己的文件不拷贝，留在卡上。`,
    photoRoot: "照片根目录",
    chooseRoot: "选择…",
    noRoot: "先选一个存放照片的文件夹，以后会记住。",
    date: "日期",
    name: "拍摄名称",
    namePlaceholder: "例如 上海站 排位赛",
    dest: "拷贝到",
    planning: "正在清点…",
    alreadyThere: (count: number) =>
      `${count.toLocaleString()} 个文件在目标位置已有，大小一致：拷贝时逐个比对哈希，一致的跳过。`,
    conflicts: (count: number) =>
      `${count.toLocaleString()} 个文件在目标位置已有同名的其他文件：这些照片不拷贝，已有的文件不会被替换。换个拍摄名称可以避开。`,
    keepsFolders: "卡上不同文件夹里有同名文件，所以保留卡上的文件夹（例如 100CANON）。",
    promise: "卡上的文件只读不改。每个文件拷贝后读回比对哈希，一致才算拷完。第一张拷完就可以开始筛。",
    start: "开始导入",
    cancel: "取消",
    noDcim: "这个位置找不到相机的 DCIM 文件夹。请选存储卡的根目录或者里面的 DCIM 文件夹。",
    copying: (label: string, done: number, total: number) =>
      `正在从 ${label} 拷贝 ${done.toLocaleString()} / ${total.toLocaleString()} 张`,
    failedSoFar: (count: number) => `${count.toLocaleString()} 张出错`,
    stop: "停止",
    doneTitle: "导入完成",
    stoppedTitle: "导入已停止",
    failedTitle: "导入没有完成",
    copied: (photos: number, files: number, size: string) =>
      `已拷贝并校验 ${photos.toLocaleString()} 张（${files.toLocaleString()} 个文件，${size}）`,
    skipped: (files: number) => `${files.toLocaleString()} 个文件此前已经拷过，哈希一致，跳过`,
    cardUntouched: "卡上的文件没有改动。",
    stopped: {
      "card-removed": "存储卡被拔出，拷贝停在这里。已拷完的照片都校验过；重新插卡导入，会接着拷剩下的。",
      cancelled: "已按你的要求停止。再次导入会跳过已经拷完的文件。",
      "destination-removed": "目标文件夹或它所在的盘不见了，拷贝停在这里。已拷完的照片都校验过；接回那个盘后再次导入，会接着拷剩下的。"
    } as Record<string, string>,
    failed: (count: number) => `${count.toLocaleString()} 个文件没有拷贝：`,
    reasons: {
      conflict: "目标位置已有同名的其他文件，没有替换",
      "verify-failed": "拷贝后读回的内容和卡上不一致，这份拷贝已丢弃"
    } as Record<string, string>,
    manifest: "校验记录",
    busy: "另一张卡正在导入，完成后再试。",
    moving: "收尾还没结束，结束后再导入。"
  },
  stackOf: (count: number) => `${count} 张连拍`,
  strip: {
    title: (size: number, at: number) => `这组连拍 ${size} 张 · 第 ${at} 张`,
    size: (size: number) => `这组连拍 ${size} 张`,
    tally: (tag: string, count: number) => `${tag} ${count}`,
    hint: "点一帧看它，双击看大图 · T 隐藏这一条",
    open: "展开这组",
    close: "收起这组",
    toggleTitle: "把这组连拍的每一张都摆进宫格（S）。再按一次收起。",
    alone: "这张不在连拍里，前后没有同组的照片。",
    behind: (fileName: string) => `${fileName}（叠在封面后面，或被筛选隐藏；点一下展开这组并看它）`,
    collapse: (count: number) => `这组连拍 ${count} 张已展开，点一下收起（S）`,
    expand: (count: number) => `${count} 张连拍，点一下展开（S）`
  },
  readings: {
    value: (value: number) => `综合 ${value}`,
    rank: (rank: number, size: number) => `第 ${rank}/${size}`,
    subject: (category: string, score: number) => `${category} ${score} 分`,
    pending: "还没有评分"
  },
  review: {
    title: "按组筛",
    position: (index: number, total: number) => `第 ${index.toLocaleString()} 组 / 共 ${total.toLocaleString()} 组`,
    decided: (count: number) => `已定 ${count.toLocaleString()} 组`,
    keeping: (size: number, kept: number) => `这组 ${size} 张，留 ${kept} 张`,
    single: (kept: boolean) => (kept ? "单张，留" : "单张，淘汰"),
    by: (names: string[]) =>
      names.length ? `按${names.join("、")}${names.length > 1 ? "综合" : ""}排序` : "还没有能比的测量",
    looks: (focus: string, subject: string, sharpness: string) => `对焦点 ${focus} · 主体 ${subject} · 最清晰处 ${sharpness}`,
    sharpBy: {
      judge: { blurred: "车是糊的（模型判断）", soft: "模型拿不准车清不清楚", sharp: "车清楚" },
      body: { blurred: "车身糊", soft: "车身偏软", sharp: "车身清楚" },
      focus: { blurred: "对焦处糊", soft: "对焦处偏软", sharp: "对焦处清楚" }
    },
    lookValue: {
      judge: (value: string) => `模型 ${value}`,
      body: (value: string) => `车身 ${value}`,
      focus: (value: string) => `对焦处 ${value}`
    },
    focusOff: "对焦框和检测到的主体不在一处：看两个框，判断是相机还是检测模型看错了",
    focusBox: "相机记下的合焦对焦点",
    keep: "留",
    reject: "淘汰",
    byHand: "手动定的",
    last: "已经是最后一组。按 Esc 回到宫格，再按 F 收尾。",
    first: "已经是第一组。",
    nothing: "这个拍摄里没有照片。",
    loadingFull: "正在载入原图…",
    noFull: "原图打不开，这是放大的预览。",
    keys: {
      confirm: "确认这组",
      fewerMore: "少留 / 多留一张",
      move: "组内移动",
      keepOne: "这张留",
      rejectOne: "这张淘汰",
      auto: "交回预选",
      skip: "先不定，下一组",
      full: "原图 1:1",
      whole: "全幅 / 主体",
      space: "空格",
      back: "回宫格",
      sweep: "明确的组一起看",
      boxes: "显示 / 隐藏框"
    },
    doubt: {
      unscored: "拿不准：检测模型还没看完这组",
      severalCars: "拿不准：这组里不止一辆车，看看每辆车是不是都留了一张",
      noSubject: "拿不准：最好的一张里没找到车或人",
      weak: (score: number) => `拿不准：要留的有一张低于 ${score} 分`,
      mixed: "拿不准：要留的几张主体不一样",
      otherSubject: "拿不准：要淘汰的里面有另一个主体的好照片",
      disagree: "拿不准：三种检测对要留的照片看法不一致",
      allBlurred: "拿不准：整组都糊，建议全部淘汰，看一眼再定",
      soft: "拿不准：要留的有一张偏软，或者模型分不清它清不清楚",
      touched: "这组里有手动定过的照片"
    },
    clear: "明确：要留的几张都是好照片",
    wholeBurst: (size: number) =>
      `再按一次 Enter，这组 ${size.toLocaleString()} 张会全部淘汰。想留一张就先按 ] 或 P。`
  },
  sweep: {
    title: "明确的组一起看",
    summary: (bursts: number, kept: number, rejected: number, bytes: string) =>
      `${bursts.toLocaleString()} 组明确：留 ${kept.toLocaleString()} 张，淘汰 ${rejected.toLocaleString()} 张（JPEG ${bytes}，RAW 另算）`,
    held: (count: number) => `你挑出 ${count.toLocaleString()} 组留到逐组看`,
    hint: "这里只显示每组要留的照片。看到不该留的，按 X 把那一组挑出来逐组看；其余按 Ctrl+Enter 一起确认。",
    spared: (count: number) => `${count.toLocaleString()} 张打了星或色标的不淘汰，留着没动`,
    locked: (need: number, done: number, unchanged: number) =>
      `先在按组筛里逐组确认 ${need.toLocaleString()} 组明确的组（各个拍摄合起来算），看预选靠不靠得住。现在确认了 ${done.toLocaleString()} 组，其中 ${unchanged.toLocaleString()} 组没改动。`,
    lockedRate: (rate: number) => `没改动的要占八成以上才放开，现在是 ${Math.round(rate * 100)}%。`,
    lockedBack: "按 Esc 回去继续逐组看。",
    nothing: "没有还没定的明确组了。剩下的组按 Esc 回去逐组看。",
    none: "这个拍摄里没有明确的组：每组都有要留的照片低于门槛，或者检测模型还没看完。按 Esc 回去逐组看。",
    done: (bursts: number, spared: number) =>
      `已确认 ${bursts.toLocaleString()} 组明确的组。` +
      (spared > 0 ? `${spared.toLocaleString()} 张打了星或色标的没有淘汰。` : "") +
      "Ctrl+Z 一次全部撤回。",
    groupOf: (kept: number, size: number) => `留 ${kept}/${size}`,
    heldTag: "逐组看",
    calibrated: (decided: number, unchanged: number) =>
      `逐组确认的 ${decided.toLocaleString()} 组明确的组里 ${unchanged.toLocaleString()} 组没改动`,
    allHeld: "明确的组都被挑出来了，没有可以一起确认的。按 Esc 回去逐组看。",
    keys: {
      confirm: "全部确认",
      hold: "这组挑出来",
      move: "移动",
      enlarge: "放大",
      back: "回按组筛"
    }
  },
  subject: {
    title: "主体评分",
    pending: "检测模型还没看到这张。打开拍摄后它就在后台一张张看，不用等。",
    none: "这台电脑上没有检测模型，连拍按清晰度排序。",
    category: { car: "车", people: "人", crowd: "人群", scene: "场景" } as Record<string, string>,
    notRacing: "检测模型把它当成了车，但它不像赛车（多半是屏幕、围栏或别的车），所以不按车来判。",
    score: (score: number) => `${score} 分`,
    parts: {
      sharpness: "主体清晰",
      crisp: "没有拖影",
      size: "主体够大",
      whole: "主体完整",
      clear: "没被挡住",
      exposure: "曝光"
    } as Record<string, string>,
    noBox: "没找到主体，按整幅画面评分。",
    hint: "分数只用来给一组连拍排先后，留哪张由你决定。",
    model: (name: string) => `检测模型：${name}`,
    progress: (done: number, total: number) => `分析主体 ${done.toLocaleString()} / ${total.toLocaleString()}`,
    failed: (reason: string) => `检测模型没能启动，连拍先按清晰度排序。（${reason}）`,
    judgeFailed: (reason: string) =>
      `判糊模型没能加载，这次车的清晰度只按像素判断，栅栏后的糊车可能显示成清楚。重启 FrameScout 会再试一次，没判过的车到时补判。（${reason}）`
  },
  measures: { judge: "模型看车", focus: "对焦点清晰度", subject: "主体评分", sharpness: "最清晰处" },
  quality: {
    title: "清晰度速检",
    pending: "还在测量。缩略图生成时一起算，不用等。",
    sharpness: "最清晰处",
    focus: "对焦点",
    look: (name: string, value: string, sharp: string, blurred: string, soft: string) =>
      `${name} ${value}（${sharp}；低于 ${blurred} 算糊，${soft} 以上算清楚）`,
    lookName: { judge: "模型看车清不清楚", body: "车身边缘锐度", focus: "对焦处锐度" },
    sharpWord: { blurred: "糊", soft: "偏软", sharp: "清楚" },
    judgeWord: { blurred: "糊", soft: "模型分不清", sharp: "清楚" },
    noFocus: "相机没有记下合焦的对焦点（不是佳能，或没对上焦）",
    whole: "整幅",
    sharpest: "本组连拍里排第一的一张（和按组筛、宫格的“最佳”一致）",
    verdict: { keep: "看起来清楚", review: "建议看一眼", reject: "建议淘汰" },
    reasons: {
      blurry: "画面里没有清楚的地方：可能失焦或手抖",
      soft: "最清楚的地方也偏软",
      smeared: "慢门追焦可能没跟住：最清楚的地方也只在一个方向上清楚，像被拖出了线",
      underexposed: "暗部大面积死黑",
      overexposed: "亮部大面积过曝",
      "panning-protected": "慢门（可能是追焦），偏软不算问题，不会建议淘汰"
    } as Record<string, string>,
    hint: "只是建议，照片怎么处理由你按 P / X 决定。保留过的照片不再提示。",
    badge: { review: "存疑" },
    pick: { best: "最佳", second: "次佳", spare: "备选", drop: "淘汰" },
    blurredTag: "糊",
    softTag: "偏软",
    doubtTag: "分不清",
    /** After 最佳 / 次佳 on a frame that is not surely sharp. */
    unsureMark: "？",
    pickWhy: (
      pick: "best" | "second" | "spare" | "drop",
      rank: number,
      size: number,
      names: string[],
      off: boolean,
      sharp: "blurred" | "soft" | "sharp" | null,
      /** What the look that judged it says, as `review.sharpBy` words it. */
      said: string
    ) =>
      names.length === 0
        ? "清晰度速检判为废片，建议淘汰"
        : sharp === "blurred"
          ? `${said}（不管同组排第几），建议淘汰`
          : (size === 1
              ? "单张，没有同组可比"
              : `同组 ${size} 张里排第 ${rank + 1}（按${names.join("、")}${names.length > 1 ? "综合" : ""}）` +
                (pick === "drop"
                  ? "，排在要留的几张之后，建议淘汰"
                  : pick === "spare"
                    ? "；本身清楚、主体完好，只是同组已留了更好的，留不留由你定"
                    : pick === "best"
                      ? "，组内最佳"
                      : "，建议一起留")) +
            (sharp === "soft" ? `；${said}` : "") +
            (off ? "；对焦框和检测到的主体不在一处" : ""),
    measured: (done: number, total: number) => `清晰度 ${done.toLocaleString()} / ${total.toLocaleString()}`
  },
  error: "出错了",
  dismiss: "关闭"
};
