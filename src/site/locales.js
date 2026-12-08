export const languages = { en: "English", ja: "日本語" };

function createLocale(language) {
  const text = (en, ja) => language === "ja" ? ja : en;
  return {
    title: text(
      "towavue | Fast Media Viewer for Images, Video, and Audio",
      "towavue｜画像・動画・音声を扱う高速メディアビューワー",
    ),
    ...(language === "ja" ? {
      keywords: "towavue, トワビュー",
      alternateName: "トワビュー",
    } : {}),
    description: text(
      "Browse images, play video and audio, and edit all three in one fast Windows 11 x64 app. towavue is free and open source.",
      "towavue（トワビュー）はWindows 11 x64用の高速メディアビューワー。画像・動画・音声をタブで開き、その場で編集できます。無料・オープンソース。",
    ),
    ogLocale: text("en_US", "ja_JP"),
    shareImageAlt: text(
      "towavue product preview with its logo and a white magnolia in the image viewer",
      "towavueのロゴと、白いモクレンを表示した画像ビューアーの製品プレビュー",
    ),
    skip: text("Skip to content", "本文へ移動"),
    home: text("towavue home", "towavue ホーム"),
    download: text("Download", "ダウンロード"),
    downloadWindows: text("Download for Windows", "Windows版をダウンロード"),
    downloading: text("Finding download…", "ダウンロードを準備中…"),
    downloadStarted: text("Your download is starting.", "ダウンロードを開始します。"),
    downloadError: text(
      "Couldn’t get the installer. Please try again or visit Releases.",
      "インストーラーを取得できませんでした。再試行するかリリースをご確認ください。",
    ),
    releases: text("Releases", "リリース"),
    license: text("License", "ライセンス"),
    language: text("Language", "言語"),
    hero: text("Ahead of every frame.", "フレームのその先へ。"),
    heroDescription: text(
      "Images, videos, and audio in one beautifully minimal workspace built in Rust, this is the last media viewer you’ll ever need.",
      "画像、動画、音声すべてに共通の舞台を。towavue（トワビュー）は現代にそぐう唯一のメディアビューワーです。",
    ),
    closingTitle: text("See what fast feels like.", "この速さを、あなたの手で。"),
    demo: {
      label: text(
        "towavue gallery preview with 20 archive images",
        "20枚の画像を並べたtowavueのギャラリープレビュー",
      ),
      gallery: text("Gallery", "ギャラリー"),
      date: text("October 13, 2026", "2026年10月13日"),
    },
    benchmark: {
      label: text("01 — BENCHMARK", "01 — ベンチマーク"),
      title: text("Windows’ fastest media viewer.", "Windows最速のメディアビューワー。"),
      description: text(
        "Built for maximum viewing speed. GPU rendering powers the interface and media display. Supported hardware-decoded video stays on the GPU through presentation, avoiding frame copies back to the CPU.",
        "閲覧の速さを追求。UIとメディアの描画をGPUで処理し、対応するハードウェアデコード動画は表示までGPU上で扱うことで、CPUへのフレーム転送を防ぎます。",
      ),
      noteLabel: text("View benchmark conditions", "測定条件を見る"),
      scale: text(
        "Our benchmark · Completion-time index · towavue = 100 · Lower is better • Windows 11 • October 9, 2026",
        "自社測定 · 処理時間の指数 · towavue = 100 · 小さいほど高速 · Windows 11 · 2026年10月9日",
      ),
      method: text(
        "Each pair compares towavue with the named app across shared workloads: 3 image operations for IrfanView; 8 video and audio operations for MPC-HC and VLC. The index is the equal-weight geometric mean of per-operation time ratios, using fixture-median benchmark scores. Faster percentages = (competitor index / 100 − 1) × 100. Development builds; results vary by file and PC.",
        "各組は、towavueと比較対象アプリに共通の操作を集計しています。IrfanViewは画像の3操作、MPC-HCとVLCは動画・音声の8操作。各操作でテストファイル間の中央値を取り、処理時間の比率を等重みの幾何平均で集約しています。高速化率 =（比較対象の指数 ÷ 100 − 1）× 100。開発ビルドでの測定値であり、結果はファイルやPCにより異なります。",
      ),
      link: text("See full benchmark", "ベンチマークの詳細"),
    },
    workspace: {
      label: text("02 — WORKSPACE", "02 — ワークスペース"),
      title: text("One workspace for all your media.", "すべてのメディアに、たったひとつの居場所を。"),
      description: text(
        "Transition between images, video, and audio inside a single cohesive window.",
        "画像、動画、音声のすべてを、単一のウィンドウ内で極めて円滑に扱います。",
      ),
      items: [
        {
          title: text("01 / IMAGES", "01 / 画像"),
          description: text(
            "Look closer. Zoom, rotate and browse stills or animations without breaking your flow.",
            "拡大、回転、ファイルの切り替えも思いのまま。静止画もアニメーションも、流れを止めずに。",
          ),
          alt: text(
            "A white magnolia in towavue’s image viewer",
            "towavueの画像ビューアーに表示された白いモクレン",
          ),
        },
        {
          title: text("02 / VIDEO", "02 / 動画"),
          description: text(
            "Scrub to the moment you need, step through frames, and pick up playback where you left off.",
            "見たい瞬間へシークし、コマ送りで確かめる。再生は前回の続きから。",
          ),
          alt: text(
            "A flowering branch in towavue’s video viewer",
            "towavueの動画ビューアーに表示された花の枝",
          ),
        },
        {
          title: text("03 / AUDIO", "03 / 音声"),
          description: text(
            "Open a track and the audio files in its folder become your playlist.",
            "曲を開くと、同じフォルダーの音声ファイルがそのままプレイリストに。",
          ),
          alt: text(
            "A folder of tracks in towavue’s audio playlist",
            "フォルダー内の曲を一覧表示するtowavueの音声プレイリスト",
          ),
        },
      ],
    },
    editing: {
      label: text("03 — EDITING", "03 — 編集"),
      title: text("Even the editing gets done.", "編集さえも、やり遂げます。"),
      description: text(
        "That crop, that short clip, that one frame worth keeping. Make the change where you already are, with no detour into another app.",
        "切り抜きたい画像、短くしたい動画、残しておきたい一コマ。別のアプリを開くことなく、その場で仕上げられます。",
      ),
      items: [
        {
          title: text("A full set of everyday edits", "日々の編集に必要な機能を"),
          description: text(
            "Crop, rotate and resize images. Trim video and audio, adjust speed and gain, or save a frame.",
            "画像の切り抜き、回転、リサイズ。動画・音声のトリミング、速度・音量の調整、フレームの保存まで。",
          ),
        },
        {
          title: text("Room to change your mind", "失う心配はいりません"),
          description: text(
            "Work non-destructively, with undo available even after saving.",
            "非破壊で編集。保存したあとでも、変更はいつでも元に戻せます。",
          ),
        },
        {
          title: text("At your fingertips", "指先一つで"),
          description: text(
            "With customizable shortcuts or the Command Palette, your work gets done without even reaching for the mouse.",
            "カスタマイズ可能なショートカットやコマンドパレットを備え、マウスに手を伸ばすことなく操作が完結します。",
          ),
        },
      ],
    },
    discovery: {
      label: text("04 — DISCOVERY", "04 — ブラウズ"),
      title: text("A place for every next step.", "次に見たいものへ、迷わずに。"),
      description: text(
        "Follow Explorer’s folder order, scan the thumbnail filmstrip or return to a recent file from the gallery.",
        "エクスプローラー順の閲覧、フィルムストリップでの移動、記憶が詰まったギャラリー表示まで。",
      ),
      items: [
        {
          title: text("Tabs that travel with you", "作業を引き継ぐタブ"),
          description: text(
            "Move tabs between windows with edits and playback position intact.",
            "編集内容と再生位置を保ったまま、ウィンドウ間でもスムーズに移動できます。",
          ),
        },
        {
          title: text("Settle into the page", "読みやすい表示で、じっくり"),
          description: text(
            "Choose a reading layout and direction, connect images into pages and go fullscreen.",
            "レイアウトと読む方向を選び、画像をつなげてページとして表示。全画面でも快適です。",
          ),
        },
        {
          title: text("Folders within reach", "フォルダーを自在に辿る"),
          description: text(
            "Move up, down, or to folders at the same level freely with the breadcrumbs or shortcuts.",
            "パンくずリストやショートカットで、親・子・同じ階層のフォルダーへ自由に移動。",
          ),
        },
      ],
    },
    timeline: {
      position: text("Playback position", "再生位置"),
      start: text("Selection start", "選択範囲の開始"),
      end: text("Selection end", "選択範囲の終了"),
      selection: text("Move selection", "選択範囲の移動"),
      instructions: text(
        "Click or drag to seek. Drag either dotted edge to resize the selection. Right-drag inside the selection to move it, or drag it with touch. Focus a control and use the arrow keys to adjust it; Shift makes larger steps. Home and End move to the limits.",
        "クリックかドラッグで再生位置を移動。両端の点線をドラッグして範囲を伸縮。範囲内の右ドラッグ、またはタッチ操作で範囲を移動できます。各操作部にフォーカスして矢印キーで調整、Shiftで大きく移動、HomeとEndで端まで移動します。",
      ),
    },
    filmstrip: {
      label: text(
        "Filmstrip preview. Hover, tap, or use the arrow keys to explore 15 archive images.",
        "フィルムストリップのプレビュー。ホバー、タップ、矢印キーで15枚の画像を選べます。",
      ),
    },
  };
}

export const locales = { en: createLocale("en"), ja: createLocale("ja") };
