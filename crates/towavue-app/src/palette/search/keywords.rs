use towavue_core::CommandId;

// Search metadata, not query-specific dispatch. Keep phrases separate so a whole
// phrase outranks a bag of words. An exhaustive match makes new commands require
// a deliberate vocabulary decision; numeric siblings share their action words.
pub(super) fn phrases(command: CommandId) -> &'static str {
    use CommandId::*;
    match command {
        OpenFile => "load|import|読み込み|ファイルを開く",
        OpenFolder => "directory|browse folder|フォルダーを開く|ディレクトリ",
        PinnedFolders => "favorite folders|pins|ピン留め|お気に入り|フォルダ",
        OpenReference => "reference board|canvas|資料|キャンバス",
        FitReferenceSelection => "zoom to selection|fit selection|選択範囲にズーム",
        ResetReferenceTransform => "reset rotation|reset scale|reset flip|変形リセット",
        ArrangeReference => "align|pack|整列",
        IncreaseReferenceOpacity | DecreaseReferenceOpacity => {
            "opacity|transparency|透明度|不透明度"
        }
        ReferenceFront => "layer order|重なり順",
        ReferenceBack => "layer order|重なり順",
        RemoveReference => "delete layer|画像を削除",
        OpenGallery => {
            "recent files|library|history grid|最近使ったファイル|履歴一覧|ギャラリー|недавние файлы|история файлов|archivos recientes|historial de archivos"
        }
        ToggleReuseFolderTab => "reuse tab|same folder tab|タブ再利用",
        ReuseFolderTabOff => "separate tabs|new tabs|タブ再利用しない",
        ReuseFolderTabAll => "reuse any media|同じフォルダーで再利用",
        ReuseFolderTabSameKind => "reuse same type|同じ種類で再利用",
        ToggleGroupDroppedImages => {
            "group dropped images selection|combine|merge|bundle images|複数画像|ドロップ|統合|結合|グループ化"
        }
        ToggleEverythingDialogs => {
            "open save as picker native dialog|開く 保存 ネイティブ ダイアログ"
        }
        ToggleTabIcons => "tab file type icons|タブアイコン|種類表示",
        ToggleTransparencyBackground => "transparent alpha checkerboard|透明|透過背景|市松模様",
        SearchEverything => "global index|all drives|everything search|全ドライブ",
        GoToFile => {
            "go to file|open file by name|jump to file|ファイルへ移動|番号で移動|ファイル名で移動"
        }
        OpenRecentFolder => {
            "open recent folder|folder history|recent directories|最近使ったフォルダーを開く|最近のフォルダー"
        }
        FocusSearch => "find in gallery|search history|検索欄|履歴検索",
        SearchCurrentFiles => {
            "find files|filter files|search files|ファイル検索|ファイルを検索|絞り込み|поиск файлов|найти файлы|buscar archivos|filtrar archivos"
        }
        ToggleFolderPin => {
            "pin folder|unpin folder|favorite|ピン留め|ピン解除|お気に入り|открепить|desfijar"
        }
        SearchCurrentFolders => {
            "find folders|filter directories|search directories|フォルダー検索|フォルダ検索|フォルダーを検索|поиск папок|найти папки|buscar carpetas|filtrar carpetas"
        }
        ShowLicenses => "copyright|third party notices|ライセンス|著作権",
        CheckForUpdates => "upgrade|latest version|更新確認|アップデート",
        Welcome => "welcome|guide|tutorial|使い方|はじめに|ガイド|руководство|guía",
        About => "version|app information|バージョン|アプリ情報",
        CloseTab => "dismiss tab|タブを閉じる",
        NextTab => "switch tab forward|次のタブ",
        PreviousTab => "switch tab backward|前のタブ",
        CloseOtherTabs => "keep current tab|他のタブを閉じる",
        CloseTabsLeft => "close preceding tabs|左のタブを閉じる",
        CloseTabsRight => "close following tabs|右のタブを閉じる",
        CloseAllTabs => "clear tabs|すべてのタブを閉じる",
        ReopenClosedTab => "restore tab|recover tab|閉じたタブを戻す",
        TogglePause => "play|pause|resume|stop|再生|停止|一時停止",
        SeekBackward => "rewind|skip back|skip backward|jump back|巻き戻し|戻る",
        SeekForward => "skip|skip ahead|skip forward|jump forward|fast forward|早送り|スキップ",
        DuplicateTab => "duplicate tab|clone tab|タブ複製|複製",
        SeekBackwardLarge => "large seek backward|long rewind|大きく巻き戻し",
        SeekForwardLarge => "large seek forward|long skip|大きく早送り",
        SeekStep => "seek seconds|skip interval|シーク秒数|移動量",
        ToggleFullscreenSeekBar => {
            "seek progress status bar|fullscreen controls|全画面|シーク|ステータスバー"
        }
        SeekMultiplier => "seek multiplier|long skip|シーク倍率",
        SeekVideo0 => "restart|beginning|jump to start|最初に戻る|先頭",
        SeekVideo10 | SeekVideo20 | SeekVideo30 | SeekVideo40 | SeekVideo50 | SeekVideo60
        | SeekVideo70 | SeekVideo80 | SeekVideo90 => {
            "jump to percent|percentage position|割合で移動"
        }
        PreviousFolder => "previous directory|前のフォルダー",
        NextFolder => "next directory|次のフォルダー",
        ParentFolder => "up folder|parent directory|一つ上|親フォルダー",
        FirstChildFolder => "enter folder|child directory|子フォルダー",
        HistoryBack => "back history|previous location|履歴を戻る",
        HistoryForward => "forward history|next location|履歴を進む",
        PreviousMedia => "previous file|previous item|前のファイル",
        NextMedia => "next file|next item|skip file|次のファイル",
        PreviousSameKind => "previous same type|前の同じ種類",
        NextSameKind => "next same type|次の同じ種類",
        ToggleFilmstrip => {
            "filmstrip|thumbnail strip|フィルムストリップ サムネイル 一列|лента|tira de imágenes"
        }
        FilmstripBottom | FilmstripTop | FilmstripLeft | FilmstripRight => {
            "filmstrip position side orientation|フィルムストリップ 位置 上下左右 配置|расположение ленты|posición de la tira"
        }
        ToggleGalleryView => "gallery view|recent thumbnails|ギャラリー表示|最近開いた",
        ToggleFolderView => {
            "thumbnails|folder view|folder overview|サムネイル一覧|画像一覧|миниатюры|лента кадров|miniaturas|tira de imágenes"
        }
        ToggleCommandPalette => "commands|actions|コマンド検索|操作検索",
        OpenKeyboardSettings => {
            "keybindings|hotkeys|shortcut settings|keyboard shortcuts|キー割り当て|ショートカットキー|ショートカット設定|горячие клавиши|сочетания клавиш|atajos de teclado|accesos directos de teclado"
        }
        ReloadShortcuts => "refresh keybindings|reload hotkeys|キー設定再読込",
        ZoomIn => "magnify|enlarge view|拡大|ズームイン",
        ZoomOut => "reduce view|shrink view|縮小|ズームアウト",
        ActualSize => "original size|100 percent|1:1|等倍|原寸",
        WindowZoom25 | WindowZoom50 | WindowZoom100 | WindowZoom200 => {
            "resize window|zoom window and media|ウィンドウサイズ|倍率"
        }
        FitWindowToZoom => "resize window|fit window to media|ウィンドウサイズ|現在のズーム",
        FitToWindow => "contain|fit whole image|全体表示|ウィンドウに合わせる",
        CoverWindow => "fill window|cover viewport|画面いっぱい",
        ResizeViewFit => "window resize behavior|resizing zoom|ウィンドウ変更時の表示",
        ResizeViewKeepArea => "retain visible region|表示範囲を維持",
        ResizeViewKeepScale => "retain zoom|倍率を維持",
        ClearSelection => "clear selection|deselect|unselect|選択解除",
        SelectAll => "selection|select entire|全選択|全体を選択",
        ExpandSelection => "grow selection|expand|選択範囲を広げる",
        ContractSelection => "shrink selection|contract|選択範囲を狭める",
        ZoomSelection => "magnify selection|選択範囲を拡大",
        ToggleReadingMode => {
            "comic|manga|book|reader|two page spread|漫画|マンガ|読書|見開き|две страницы|комиксы|манга|doble página|cómic"
        }
        IncreaseReadingPages => "more pages|increase spread|表示ページを増やす",
        DecreaseReadingPages => "fewer pages|decrease spread|表示ページを減らす",
        ToggleReadingAxis => "vertical reading|horizontal reading|scroll direction|縦読み|横読み",
        ReverseReadingOrder => {
            "reading direction|right to left|left to right|右開き|左開き|読む順序"
        }
        MediaOrder => concat!(
            "file order|sort files|file sorting|media sort order|sort by name|sort by filename|sort by date|",
            "explorer shell|name created modified accessed size extension|ascending descending|",
            "メディア並び順|ファイルの並び順|ファイル順|ファイル並び順|ファイルの並べ替え|ファイル並べ替え|ファイルを並べ替え|ファイルソート|",
            "名前順 ファイル名順 日付順 作成日時 更新日時 アクセス日時 サイズ順 拡張子順 昇順 降順 エクスプローラー順|",
            "порядок файлов|сортировка файлов|сортировать файлы|по имени дате размеру расширению|",
            "orden de archivos|ordenar archivos|ordenar ficheros|ordenar por nombre fecha tamaño extensión"
        ),
        DirectoryOrder => concat!(
            "folder sorting|sort folders|directory order|sort directories|sort by name|sort by date|",
            "explorer shell|created modified accessed|ascending descending|",
            "フォルダー並び順|フォルダの並び順|フォルダ順|フォルダ並び順|フォルダーの並べ替え|フォルダの並べ替え|フォルダーを並べ替え|フォルダーソート|フォルダソート|",
            "名前順 日付順 作成日時 更新日時 アクセス日時 昇順 降順 エクスプローラー順|",
            "порядок папок|сортировка папок|сортировать папки|по имени дате|",
            "orden de carpetas|ordenar carpetas|ordenar directorios|ordenar por nombre fecha"
        ),
        ReloadFolderOrder => {
            "refresh sort|rescan folder|reload file order|refresh folder order|並び順を再読込|並び順を更新|フォルダー再読み込み|обновить порядок файлов|обновить сортировку|actualizar orden|recargar carpeta"
        }
        ReadingLeft => "read left|左へ読む",
        ReadingRight => "read right|右へ読む",
        IncreaseReadingFirstPage => "offset spread forward|見開き開始を進める",
        DecreaseReadingFirstPage => "offset spread backward|見開き開始を戻す",
        Undo => "revert edit|undo change|取り消し|元に戻す",
        Redo => "repeat undone edit|やり直し",
        ApplyCrop => "crop selection|cut image|trim picture|切り抜き|トリミング",
        DeleteTimeSelection => {
            "remove selected time|cut selection|erase segment|時間範囲削除|区間削除"
        }
        KeepTimeSelection => {
            "crop selection|trim selection|keep only selected time|切り抜き|トリミング|選択範囲だけ残す"
        }
        MuteAudioTrack => {
            "mute track|exclude track|remove audio|output track|トラックミュート|音声除外|音を消す"
        }
        PlayTimeSelection => "preview selection|play range|区間再生|選択範囲を再生",
        RotateClockwise => "turn right|rotate right|右回転|時計回り",
        RotateCounterclockwise => "turn left|rotate left|左回転|反時計回り",
        RotateFineClockwise => "fine rotate right|右微回転",
        RotateFineCounterclockwise => "fine rotate left|左微回転",
        FlipHorizontal => "mirror|mirror horizontal|reflect horizontal|左右反転|鏡像",
        FlipVertical => "mirror|mirror vertical|reflect vertical|上下反転|鏡像",
        SetTrimStart => "mark in|selection start|in point|範囲開始|始点",
        SetTrimEnd => "mark out|selection end|out point|範囲終了|終点",
        VolumeDown => "quieter|softer|lower volume|音量を下げる|小さく",
        VolumeUp => "louder|raise volume|音量を上げる|大きく",
        ToggleMute => "unmute|sound off|sound on|消音|ミュート解除",
        CycleVolumeStep => "volume increment|volume sensitivity|音量刻み|音量ステップ",
        VolumeStepTwo | VolumeStepFive | VolumeStepTen => "volume increment percent|音量刻み",
        AudioRepeatOff => "no repeat|stop looping audio|リピートなし",
        AudioRepeatAll => "loop playlist|repeat playlist|全曲リピート",
        AudioStopAfterTrack => "stop after current track|stop at end|自動送りを停止|曲末で停止",
        AudioRepeatOne => "loop song|repeat track|一曲リピート",
        FolderNavigationStop => "folder end stop|no wrap navigation|フォルダー末尾で停止",
        FolderNavigationLoop => "wrap navigation|loop folder|フォルダー内を循環",
        RateDown => "speed|slow|slower|slow down|playback speed|減速|ゆっくり|再生速度",
        RateUp => "speed|fast|faster|speed up|playback speed|加速|倍速|速く|再生速度",
        ResetRate => "normal speed|reset speed|1x|等速|標準速度",
        EditSpeed => {
            "speed|fast|slow|change speed|duration|stretch time|再生速度|速度変更|長さ変更|倍速"
        }
        DeleteFile => "remove|erase|trash|削除|消去|ゴミ箱",
        RenameFile => "change name|filename|名前変更|リネーム",
        MoveFile => "relocate|move folder|ファイル移動|移動先",
        Save => "export|write|store|保存|書き出し",
        ExportAs => "export|save|save as|write|store|convert|保存|書き出し|変換",
        ExportAudio => "save audio|extract audio|rip audio|convert audio|音声抽出|音声保存",
        ExportFrame => {
            "save frame|snapshot|screenshot|capture frame|still image|フレーム保存|静止画|スクリーンショット"
        }
        AudioExportOptions => {
            "audio encoding|audio codec|bitrate|sample rate|channels|音声形式|ビットレート|サンプルレート"
        }
        MetadataExportOptions => "exif|tags|metadata privacy|位置情報|メタデータ|タグ",
        ToggleTimeline => "waveform|time editor|波形|タイムライン|時間編集",
        ToggleHardwareEncode => "gpu encoding|hardware acceleration|ハードウェアエンコード|gpu",
        ExportQualityHigh | ExportQualityBalanced | ExportQualitySmaller => {
            "compression|file size|image quality|video quality|圧縮|画質|ファイルサイズ"
        }
        ToggleExpandedMedia => {
            "expand media|hide toolbar|hide status bar|window|メディア領域|拡大|ツールバー|ステータスバー"
        }
        ToggleFullscreen => "full screen|maximize view|全画面|フルスクリーン",
        PreviousImage => "previous picture|previous page|前の画像|前のページ",
        NextImage => "next picture|next page|次の画像|次のページ",
        FirstImage => "first picture|first page|先頭画像|最初のページ",
        LastImage => "last picture|last page|末尾画像|最後のページ",
        CopyFile => "clipboard original|元ファイル|コピー",
        PasteFiles => "clipboard files|貼り付け|ペースト",
        FileProperties => "shell properties|プロパティ",
        CopyFilePath => {
            "copy location|clipboard path|copy full path|パスコピー|パスをコピー|フルパス|場所コピー|скопировать путь|полный путь|copiar ruta|ruta completa"
        }
        RevealFile => {
            "explorer|show in folder|file location|open containing folder|エクスプローラー|保存場所|ファイルの場所を開く|открыть папку файла|показать в папке|abrir ubicación del archivo|mostrar en carpeta"
        }
        CopyImage => "copy pixels|clipboard image|copy current frame|画像コピー|フレームをコピー",
        PasteImage | PasteImageNewTab => "clipboard|import clipboard|貼り付け|クリップボード",
        ResizeImage => "resample image|image dimensions|image resolution|画像サイズ|解像度変更",
        ResizeVideo => "resample video|video dimensions|video resolution|動画サイズ|動画解像度",
        ToggleImageInterpolation => {
            "nearest neighbor|pixelated|smooth zoom|補間|ドット表示|なめらか"
        }
        ToggleImageMinification => "downscale filter|shrink quality|縮小品質|縮小フィルター",
        CycleAudioRepeat => "loop audio|repeat song|repeat playlist|リピート|音声ループ",
        CycleVideoTrack => "video track|video stream|angle|camera|映像切替|映像トラック|別アングル",
        CycleAudioTrack => "soundtrack|audio language|dubbing|音声切替|吹き替え",
        DisplayLanguage => "language|english|japanese|russian|spanish|español|idioma|言語|язык",
        SubtitleTextSize => "subtitle size|captions|字幕サイズ",
        SubtitlePosition | SubtitleOriginalPosition => {
            "subtitle position|caption placement|字幕位置"
        }
        SubtitleTiming => "subtitle offset|caption delay|字幕タイミング",
        ClearRecentlyOpened => "clear recent files and folders|最近の履歴消去",
        LoadSubtitles => "captions|subtitle file|srt|ass|字幕読み込み",
        ToggleSubtitles => "show captions|hide captions|字幕表示|字幕非表示",
        ToggleVideoRepeat => "loop video|repeat movie|動画ループ|動画リピート",
        ToggleAudioShuffle => "random order|random playback|ランダム再生|シャッフル",
        PreviousVideoFrame => "frame back|step backward|previous frame|コマ戻し",
        NextVideoFrame => "frame advance|step forward|next frame|コマ送り",
        JumpImagesBackward1 | JumpImagesBackward2 | JumpImagesBackward3 | JumpImagesBackward4
        | JumpImagesBackward5 | JumpImagesBackward6 | JumpImagesBackward7 | JumpImagesBackward8
        | JumpImagesBackward9 | JumpImagesBackward10 => {
            "skip images backward|jump pages back|画像を飛ばして戻る"
        }
        JumpImagesForward1 | JumpImagesForward2 | JumpImagesForward3 | JumpImagesForward4
        | JumpImagesForward5 | JumpImagesForward6 | JumpImagesForward7 | JumpImagesForward8
        | JumpImagesForward9 | JumpImagesForward10 => {
            "skip images forward|jump pages ahead|画像を飛ばして進む"
        }
        SelectAspectSquare => "square selection|1:1|正方形",
        SelectAspectFourThree
        | SelectAspectThreeFour
        | SelectAspectThreeTwo
        | SelectAspectTwoThree
        | SelectAspectSixteenNine
        | SelectAspectNineSixteen => "aspect ratio selection|比率選択|アスペクト比",
        AdjustImageColor => {
            "tone curve|saturation|contrast|color adjustment|色編集|彩度|コントラスト"
        }
        FreeRotateImage => "rotation angle|straighten image|傾き補正|画像回転角度",
        FreeRotateVideo => "rotation angle|straighten video|傾き補正|動画回転角度",
        StepAudioBackward => "audio step back|audio rewind|音声を戻す",
        StepAudioForward => "audio step ahead|audio skip forward|音声を進める",
    }
}
