//! Typed templates keep interpolation checked for every supported language.
use super::Language;

mod spanish;

/// Total operation size and eligible conflicts can differ, even for a single
/// named conflict. Keep the action labels tied to the latter.
pub struct FileConflicts {
    pub title: &'static str,
    pub operation: String,
    pub message: String,
    pub replace: &'static str,
    pub skip: &'static str,
}

pub fn file_conflicts(
    language: Language,
    moving: bool,
    total: usize,
    source: Option<&str>,
    dest: &str,
    count: usize,
    name: &str,
) -> FileConflicts {
    let one = count == 1;
    let n = total;
    match language {
        Language::English => {
            let action = if moving { "Moving" } else { "Copying" };
            let items = if n == 1 { "item" } else { "items" };
            let from = source.unwrap_or("multiple folders");
            FileConflicts {
                title: "Replace or Skip Files",
                operation: format!("{action} {n} {items} from {from} to {dest}"),
                message: if one {
                    format!("The destination already has a file named {name}")
                } else {
                    format!("The destination has {count} files with the same names")
                },
                replace: if one {
                    "Replace the file in the destination"
                } else {
                    "Replace the files in the destination"
                },
                skip: if one {
                    "Skip this file"
                } else {
                    "Skip these files"
                },
            }
        }
        Language::Japanese => {
            let action = if moving { "移動" } else { "コピー" };
            let from = source.unwrap_or("複数のフォルダー");
            FileConflicts {
                title: "ファイルの置き換えまたはスキップ",
                operation: format!("{from} から {dest} へ {n} 個の項目を{action}中"),
                message: if one {
                    format!("{action}先には既に「{name}」があります")
                } else {
                    format!("{action}先に同じ名前のファイルが {count} 個あります")
                },
                replace: if moving {
                    "移動先のファイルを置き換える"
                } else {
                    "コピー先のファイルを置き換える"
                },
                skip: if one {
                    "このファイルをスキップ"
                } else {
                    "これらのファイルをスキップ"
                },
            }
        }
        Language::Russian => {
            let action = if moving {
                "Перемещение"
            } else {
                "Копирование"
            };
            let from = source.unwrap_or("нескольких папок");
            FileConflicts {
                title: "Заменить или пропустить файлы",
                operation: format!("{action} из «{from}» в «{dest}» (объектов: {n})"),
                message: if one {
                    format!("В папке назначения уже есть файл «{name}»")
                } else {
                    format!("Файлов с такими же именами в папке назначения: {count}")
                },
                replace: if one {
                    "Заменить файл в папке назначения"
                } else {
                    "Заменить файлы в папке назначения"
                },
                skip: if one {
                    "Пропустить этот файл"
                } else {
                    "Пропустить эти файлы"
                },
            }
        }
        Language::Spanish => {
            let action = if moving { "Moviendo" } else { "Copiando" };
            let items = if n == 1 { "elemento" } else { "elementos" };
            let from = source.unwrap_or("varias carpetas");
            FileConflicts {
                title: "Reemplazar u omitir archivos",
                operation: format!("{action} {n} {items} de {from} a {dest}"),
                message: if one {
                    format!("Ya hay un archivo llamado «{name}» en el destino")
                } else {
                    format!("Hay {count} archivos con los mismos nombres en el destino")
                },
                replace: if one {
                    "Reemplazar el archivo en el destino"
                } else {
                    "Reemplazar los archivos en el destino"
                },
                skip: if one {
                    "Omitir este archivo"
                } else {
                    "Omitir estos archivos"
                },
            }
        }
    }
}

#[test]
fn conflict_labels_distinguish_total_files_from_name_matches() {
    let one = file_conflicts(
        Language::English,
        false,
        1,
        Some("source"),
        "out",
        1,
        "A.bmp",
    );
    assert_eq!(one.operation, "Copying 1 item from source to out");
    assert_eq!(
        one.message,
        "The destination already has a file named A.bmp"
    );
    assert_eq!(one.skip, "Skip this file");
    let many = file_conflicts(Language::English, true, 3, None, "out", 2, "A.bmp");
    assert_eq!(
        many.operation,
        "Moving 3 items from multiple folders to out"
    );
    assert_eq!(
        many.message,
        "The destination has 2 files with the same names"
    );
    assert_eq!(many.replace, "Replace the files in the destination");
}

pub fn pin_media_counts(
    language: Language,
    images: usize,
    videos: usize,
    audio: usize,
) -> [String; 3] {
    let counted = |n, one, many| format!("{n} {}", if n == 1 { one } else { many });
    match language {
        Language::English => [
            counted(images, "image", "images"),
            counted(videos, "video", "videos"),
            counted(audio, "audio file", "audio files"),
        ],
        Language::Japanese => [
            format!("画像 {images} 件"),
            format!("動画 {videos} 件"),
            format!("音声 {audio} 件"),
        ],
        Language::Russian => [
            format!("{images} фото"),
            format!("{videos} видео"),
            format!("{audio} аудио"),
        ],
        Language::Spanish => [
            counted(images, "imagen", "imágenes"),
            counted(videos, "video", "videos"),
            counted(audio, "audio", "audios"),
        ],
    }
}

pub fn calendar_day(language: Language, name: &str, year: u16, month: u16, day: u16) -> String {
    match language {
        Language::English => format!("{name} {day}, {year}"),
        Language::Japanese => format!("{year}年{name}{day}日"),
        Language::Russian => format!("{day:02}.{month:02}.{year}"),
        Language::Spanish => format!("{day} de {name} de {year}"),
    }
}

pub fn reading_status_parts(
    language: Language,
    pages_hint: &str,
    pages: usize,
    first_hint: &str,
    first: usize,
) -> [String; 2] {
    [
        reading_pages(language, pages_hint, pages),
        reading_first(language, first_hint, first),
    ]
}

pub fn reading_status(
    language: Language,
    pages_hint: &str,
    pages: usize,
    first_hint: &str,
    first: usize,
) -> String {
    reading_status_parts(language, pages_hint, pages, first_hint, first).join(" · ")
}

macro_rules! templates {
    ($($name:ident($($arg:ident: $ty:ty),*) => ($english:literal, $japanese:literal $(, $russian:literal)?),)*) => {
        $(pub fn $name(language: Language, $($arg: $ty),*) -> String {
            match language {
                Language::English => format!($english, $($arg = $arg),*),
                Language::Japanese => format!($japanese, $($arg = $arg),*),
                Language::Russian => format!(templates!(@ru $english $(, $russian)?), $($arg = $arg),*),
                Language::Spanish => spanish::$name($($arg),*),
            }
        })*

        #[cfg(test)]
        const TEMPLATES: &[(&str, &str)] = &[$((stringify!($name), $english),)*];
    };
    (@ru $english:literal, $russian:literal) => { $russian };
    (@ru $english:literal) => { $english };
}

templates! {
    folder_watch_windows_failed(detail: &str) => ("Windows folder monitoring failed: {detail}", "Windowsのフォルダー監視に失敗しました: {detail}", "Ошибка отслеживания папки в Windows: {detail}"),
    folder_watch_thread_failed(detail: &str) => ("folder monitoring thread could not start: {detail}", "フォルダー監視の処理を開始できませんでした: {detail}", "Не удалось запустить поток отслеживания папки: {detail}"),
    missing_media_helper(path: &str) => ("required media helper is missing: {path}", "必要なメディア補助プログラムが見つかりません: {path}", "Отсутствует обязательная вспомогательная программа для работы с медиа: {path}"),
    missing_license_guide(path: &str) => ("Packaged licenses and sources are unavailable. Expected: {path}", "同梱のライセンスとソースコードが見つかりません。確認先: {path}", "Лицензии и исходные коды из комплекта недоступны. Ожидалось: {path}"),
    frame_image_unexpected(actual_width: u32, actual_height: u32, actual_format: &str, expected_width: u32, expected_height: u32, expected_format: &str) => ("unexpected edited frame: {actual_width}x{actual_height} {actual_format}, expected {expected_width}x{expected_height} {expected_format}", "編集後のフレームが一致しません。実際の値: {actual_width}x{actual_height} {actual_format}、必要な値: {expected_width}x{expected_height} {expected_format}", "Неожиданный кадр после редактирования: {actual_width}x{actual_height} {actual_format}, ожидалось {expected_width}x{expected_height} {expected_format}"),
    metadata_source_xmp(format: &str) => ("{format} XMP", "{format} XMP", "{format} XMP"),
    metadata_source_xmp_language(format: &str, tag: &str) => ("{format} XMP ({tag})", "{format} XMP（{tag}）", "{format} XMP ({tag})"),
    metadata_source_xmp_creator(format: &str, creator: usize) => ("{format} XMP (creator {creator})", "{format} XMP（作成者{creator}）", "{format} XMP (создатель {creator})"),
    export_jpeg_validation(status: &str, detail: &str) => ("JPEG decode validation failed ({status}): {detail}", "JPEGのデコード検証に失敗しました（{status}）: {detail}", "Ошибка проверки декодирования JPEG ({status}): {detail}"),
    export_process_exit(status: &str) => ("process exited with {status}", "処理が終了しました: {status}", "Процесс завершился: {status}"),
    export_metadata_not_retained(field: &str) => ("Output format did not retain the requested '{field}' metadata; existing target unchanged", "出力形式で指定した「{field}」メタデータを保持できませんでした。既存の保存先は変更していません", "Формат вывода не сохранил запрошенное поле метаданных '{field}'; существующий целевой файл не изменён"),
    export_geometry_changed(operation: &str, expected_size: (u32, u32), expected_aspect: f32, size: (u32, u32), aspect: f32) => ("{operation} input changed: expected {expected_size:?} SAR {expected_aspect}, found {size:?} SAR {aspect}", "{operation}の入力が変わりました。必要な値: {expected_size:?} SAR {expected_aspect}、実際の値: {size:?} SAR {aspect}", "Входные параметры операции «{operation}» изменились: ожидалось {expected_size:?} с SAR {expected_aspect}, получено {size:?} с SAR {aspect}"),
    export_loudness_refused(target_integrated: f64, tolerance: f64, target_peak: f64, attempts: usize, measured_integrated: f64, measured_peak: f64) => ("Encoded audio did not meet {target_integrated:.1} LUFS (+/-{tolerance:.1} LU) / maximum {target_peak:.1} dBTP after {attempts} attempts: measured {measured_integrated:.2} LUFS / {measured_peak:.2} dBTP; nothing was published", "エンコード後の音声が{attempts}回の試行で{target_integrated:.1} LUFS（±{tolerance:.1} LU）／最大{target_peak:.1} dBTPを満たしませんでした。測定値: {measured_integrated:.2} LUFS／{measured_peak:.2} dBTP。ファイルは保存していません", "Закодированное аудио не достигло целевого уровня {target_integrated:.1} LUFS (±{tolerance:.1} LU) / максимума {target_peak:.1} dBTP после {attempts} попыток: измерено {measured_integrated:.2} LUFS / {measured_peak:.2} dBTP; ничего не опубликовано"),
    export_animation_preparation(error: &str) => ("animation frame preparation failed: {error}", "アニメーションフレームの準備に失敗しました: {error}", "Ошибка подготовки кадров анимации: {error}"),
    export_millisecond_delay(delay: u32, format: &str, alternative: &str) => ("{delay} ms frame delay cannot be represented exactly in {format}; use {alternative} output", "{delay} msのフレーム遅延を{format}で正確に表現できません。{alternative}出力を使用してください", "Задержку кадра {delay} мс нельзя точно представить в формате {format}; используйте формат вывода {alternative}"),
    export_exact_delay(format: &str, alternative: &str) => ("frame delay cannot be represented exactly in {format}; use {alternative} output", "フレーム遅延を{format}で正確に表現できません。{alternative}出力を使用してください", "Задержку кадра нельзя точно представить в формате {format}; используйте формат вывода {alternative}"),
    export_xmp_unsupported_field(field: &str) => ("'{field}' is not supported; XMP currently supports Title, Artist, Album, Composer, Genre, Date, Track, Comment and Copyright", "「{field}」には対応していません。XMPで現在使用できる項目はタイトル、アーティスト、アルバム、作曲者、ジャンル、日付、トラック番号、コメント、著作権です", "'{field}' не поддерживается; сейчас XMP поддерживает поля: название, исполнитель, альбом, композитор, жанр, дата, трек, комментарий и авторские права"),
    avif_duplicate_box(kind: &str) => ("duplicate {kind} box", "{kind}ボックスが重複しています", "Повторяющийся бокс {kind}"),
    export_sequence_child(child: &str, parent: &str) => ("unexpected sequence child {child} in {parent}", "シーケンスの{parent}に予期しない子要素{child}があります", "Неожиданный дочерний бокс {child} в {parent}"),
    recovery_original_retained(error: &str, directory: &str) => ("{error}; document original retained in {directory}", "{error}。元のドキュメントを{directory}に保持しています", "{error}; оригинал документа сохранён в {directory}"),
    audio_tempo_failed(error: &str) => ("audio tempo processing failed: {error}", "音声の速度処理に失敗しました: {error}", "Ошибка обработки темпа аудио: {error}"),
    audio_unsupported_format(rate: u32, channels: u16) => ("unsupported audio format: {rate} Hz, {channels} channels", "未対応の音声形式です: {rate} Hz、{channels}チャンネル", "Неподдерживаемый формат аудио: {rate} Гц, каналов: {channels}"),
    audio_wasapi_failed(error: &str) => ("WASAPI output failed: {error}", "WASAPI音声出力に失敗しました: {error}", "Ошибка вывода WASAPI: {error}"),
    playback_probe_failed(error: &str) => ("media probing failed: {error}", "メディアの情報を取得できませんでした: {error}", "Ошибка анализа медиа: {error}"),
    playback_audio_failed(error: &str) => ("audio output failed: {error}", "音声出力に失敗しました: {error}", "Ошибка вывода звука: {error}"),
    playback_thread_failed(error: &str) => ("the decode thread could not start: {error}", "デコード処理を開始できませんでした: {error}", "Не удалось запустить поток декодирования: {error}"),
    background_pipeline_recovery_failed(error: &str) => ("Background pipeline recovery failed: {error}", "バックグラウンドの再生処理を復旧できません: {error}", "Ошибка восстановления фонового конвейера: {error}"),
    render_d3d11(error: &str) => ("D3D11 failed: {error}", "D3D11の処理に失敗しました: {error}", "Ошибка d3D11: {error}"),
    render_device_removed(error: &str) => ("the D3D11 device was removed: {error}", "D3D11デバイスを利用できなくなりました: {error}", "Устройство D3D11 было удалено: {error}"),
    graphics_device_recovery_failed(error: &str) => ("D3D11 device recovery failed: {error}", "D3D11デバイスを復旧できません: {error}", "Ошибка восстановления устройства D3D11: {error}"),
    graphics_surface_recovery_failed(error: &str) => ("D3D11 surface recovery failed: {error}", "D3D11の表示領域を復旧できません: {error}", "Ошибка восстановления поверхности D3D11: {error}"),
    graphics_pipeline_recovery_failed(error: &str) => ("D3D11 pipeline recovery failed: {error}", "D3D11の再生処理を復旧できません: {error}", "Ошибка восстановления конвейера D3D11: {error}"),
    detailed_waveform_failed(error: &str) => ("Detailed waveform unavailable: {error}", "詳細な波形を取得できません: {error}", "Подробная форма волны недоступна: {error}"),
    update_http_status(status: u32) => ("Update server returned HTTP {status}", "更新サーバーがHTTP {status}を返しました", "Сервер обновлений вернул HTTP {status}"),
    helper_setup_exit(code: i32) => ("Setup exited with code {code}.", "セットアップが終了コード{code}で終了しました。", "Программа установки завершилась с кодом {code}."),
    update_helper_exited(status: &str, detail: &str) => ("Update helper exited before readiness ({status}): {detail}", "更新用の補助プロセスが準備完了前に終了しました（{status}）: {detail}", "Вспомогательный процесс обновления завершился до готовности ({status}): {detail}"),
    update_unavailable(error: &str) => ("Update unavailable: {error}", "更新を利用できません: {error}", "Обновление недоступно: {error}"),
    language_restart_failed(error: &str) => ("towavue could not relaunch: {error}\nStart towavue manually to apply the saved language.", "towavueを再起動できませんでした: {error}\n手動でtowavueを起動すると、保存した表示言語が適用されます。", "Не удалось перезапустить towavue: {error}\nЗапустите towavue вручную, чтобы применить сохранённый язык."),
    image_open_failed(error: &str) => ("could not open image: {error}", "画像を開けません: {error}", "Не удалось открыть изображение: {error}"),
    image_decode_failed(error: &str) => ("could not decode image: {error}", "画像を読み込めません: {error}", "Не удалось декодировать изображение: {error}"),
    gif_decode_failed(error: &str) => ("could not decode GIF: {error}", "GIFを読み込めません: {error}", "Не удалось декодировать GIF: {error}"),
    ffmpeg_image_decode_failed(error: &str) => ("FFmpeg could not decode image: {error}", "FFmpegで画像を読み込めません: {error}", "FFmpeg не удалось декодировать изображение: {error}"),
    avif_decode_failed(error: &str) => ("could not decode AVIF: {error}", "AVIFを読み込めません: {error}", "Не удалось декодировать AVIF: {error}"),
    png_decode_failed(error: &str) => ("could not decode PNG: {error}", "PNGを読み込めません: {error}", "Не удалось декодировать PNG: {error}"),
    apng_encode_failed(error: &str) => ("could not encode APNG export frames: {error}", "書き出し用のAPNGフレームを生成できません: {error}", "Не удалось закодировать кадры для экспорта APNG: {error}"),
    frame_extract_failed(error: &str) => ("could not extract video frame: {error}", "動画フレームを取り出せません: {error}", "Не удалось извлечь кадр видео: {error}"),
    ffmpeg_decode_failed(error: &str) => ("FFmpeg failed: {error}", "FFmpegの処理に失敗しました: {error}", "Ошибка FFmpeg: {error}"),
    hardware_decode_unavailable(error: &str) => ("D3D11VA is unavailable: {error}", "D3D11VAを利用できません: {error}", "D3D11VA недоступен: {error}"),
    decode_worker_start_failed(error: &str) => ("a decode worker could not start: {error}", "メディアの読み込み処理を開始できません: {error}", "Не удалось запустить рабочий поток декодирования: {error}"),
    image_texture_limit(limit: usize) => ("Image dimensions exceed this graphics device's {limit}px texture limit", "画像サイズがこのGPUの画像サイズ上限（{limit}px）を超えています", "Размеры изображения превышают предельный размер текстуры {limit}px для этого графического устройства"),
    file_preview(path: &str) => ("Preview: {path}", "プレビュー: {path}", "Предпросмотр: {path}"),
    tab_metadata_unavailable(error: &str) => ("Tab metadata unavailable: {error}", "タブのメタデータを取得できません: {error}", "Метаданные вкладки недоступны: {error}"),
    recent_files_unavailable(error: &str) => ("Recent files unavailable: {error}", "最近使ったファイルを取得できません: {error}", "Недавние файлы недоступны: {error}"),
    command_history_unavailable(error: &str) => ("Command history unavailable: {error}", "コマンド履歴を取得できません: {error}", "История команд недоступна: {error}"),
    file_search_folder_failed(error: &str) => ("Cannot search this folder: {error}", "このフォルダーを検索できません: {error}", "Не удалось выполнить поиск в этой папке: {error}"),
    export_start_failed(error: &str) => ("could not start FFmpeg export: {error}", "FFmpegの書き出しを開始できませんでした: {error}", "Не удалось запустить экспорт через FFmpeg: {error}"),
    ffmpeg_export_failed(error: &str) => ("FFmpeg export failed: {error}", "FFmpegの書き出しに失敗しました: {error}", "Ошибка экспорта через FFmpeg: {error}"),
    export_output_failed(error: &str) => ("could not prepare or publish export: {error}", "書き出しの準備または保存先への書き込みに失敗しました: {error}", "Не удалось подготовить или опубликовать экспорт: {error}"),
    file_operation_failed(error: &str) => ("file operation failed: {error}", "ファイル操作に失敗しました: {error}", "Ошибка файловой операции: {error}"),
    windows_file_operation_failed(error: &str) => ("Windows file operation failed: {error}", "Windowsのファイル操作に失敗しました: {error}", "Ошибка файловой операции в Windows: {error}"),
    file_deletion_recovery(message: &str, directory: &str) => ("file deletion failed and the original source cannot be verified: {message}; retained file directory: {directory}", "ファイルの削除に失敗し、元ファイルの状態を確認できません: {message}。保持したファイルのフォルダー: {directory}", "Не удалось удалить файл, а исходный источник проверить невозможно: {message}; каталог сохранённого файла: {directory}"),
    source_save_failed(error: &str) => ("source save failed: {error}", "上書き保存に失敗しました: {error}", "Ошибка сохранения источника: {error}"),
    source_replacement_recovery(message: &str, directory: &str) => ("source replacement needs recovery: {message}; preserved files: {directory}", "元ファイルの置き換えに復旧が必要です: {message}。保持したファイル: {directory}", "Замена источника требует восстановления: {message}; сохранённые файлы: {directory}"),
    configuration_missing_equals(file: &str, line: usize) => ("{file} line {line} is missing '='", "{file}の{line}行目に「=」がありません", "В файле {file} в строке {line} отсутствует '='"),
    configuration_unknown_command(file: &str, line: usize) => ("unknown command on {file} line {line}", "{file}の{line}行目に不明なコマンドがあります", "Неизвестная команда в файле {file}, строка {line}"),
    configuration_invalid_shortcut(line: usize) => ("invalid shortcut on shortcuts.conf line {line}", "shortcuts.confの{line}行目のショートカットが不正です", "Некорректное сочетание клавиш в файле shortcuts.conf, строка {line}"),
    configuration_fallback(details: &str, file_menu: &str, reload: &str) => ("Using built-in defaults for the settings below. Existing configuration files have not been changed.\n\n{details}\n\nCorrect these files, then choose {file_menu} > {reload} from the towavue menu.", "以下の設定には初期設定を使用しています。既存の設定ファイルは変更していません。\n\n{details}\n\nファイルを修正してから、towavueのメニューで「{file_menu}」>「{reload}」を選択してください。", "Используются встроенные значения по умолчанию для указанных ниже параметров. Существующие файлы конфигурации не изменены.\n\n{details}\n\nИсправьте эти файлы, затем выберите {file_menu} > {reload} в меню towavue."),
    selection_edge_focus(label: &str, value: u32) => ("{label}: {value} · Arrow keys adjust", "{label}: {value} · 矢印キーで調整", "{label}: {value} · настройка стрелками"),
    track_duration_suffix(time: &str) => (" · Duration {time}", " · 長さ {time}", " · Длительность {time}"),
    preview_near(time: &str) => ("Preview near {time}", "{time}付近のプレビュー", "Предпросмотр около {time}"),
    seek_preview_unavailable(time: &str) => ("{time} · No preview", "{time} · プレビューなし", "{time} · Нет предпросмотра"),
    audio_order_failed(error: &str) => ("Audio order unavailable: {error}", "音声ファイルの並び順を取得できません: {error}", "Порядок аудиофайлов недоступен: {error}"),
    frame_step_failed(error: &str) => ("Frame step: {error}", "コマ送り: {error}", "Шаг кадра: {error}"),
    hold_speed_progress(progress: u8, target: &str, hint: &str) => ("2× · {progress}% to lock {target}{hint}", "2× · {target}への固定まで{progress}%{hint}", "2× · {progress}% до фиксации {target}{hint}"),
    image_paste_failed(error: &str) => ("Could not paste image: {error}", "画像を貼り付けられませんでした: {error}", "Не удалось вставить изображение: {error}"),
    view_preference_failed(error: &str) => ("Could not restore or save settings: {error}", "設定を復元または保存できませんでした: {error}", "Не удалось восстановить или сохранить настройки: {error}"),
    playback_volume_save_failed(error: &str) => ("Could not save playback volume: {error}", "再生音量を保存できませんでした: {error}", "Не удалось сохранить громкость воспроизведения: {error}"),
    video_resume_failed(error: &str) => ("Video resume unavailable: {error}", "動画の再生位置を復元できません: {error}", "Возобновление видео недоступно: {error}"),
    video_position_save_failed(error: &str) => ("Could not save video position: {error}", "動画の再生位置を保存できませんでした: {error}", "Не удалось сохранить позицию видео: {error}"),
    video_positions_clear_failed(error: &str) => ("Could not clear video positions: {error}", "動画の再生位置を消去できませんでした: {error}", "Не удалось очистить позиции видео: {error}"),
    selected_aspect(x: u32, y: u32, width: u32, height: u32) => ("Selection {x}:{y} ({width} x {height} pixels)", "選択範囲 {x}:{y}（{width} × {height} ピクセル）", "Выделение {x}:{y} ({width} x {height} пикселей)"),
    saved_file(path: &str) => ("Saved {path}", "保存しました: {path}", "Сохранено: {path}"),
    track_drag_failed(error: &str) => ("Could not start track drag: {error}", "曲のドラッグ操作を開始できませんでした: {error}", "Не удалось начать перетаскивание дорожки: {error}"),
    video_export_quality(label: &str) => ("Video export quality: {label}", "動画の書き出し品質: {label}", "Качество экспорта видео: {label}"),
    tab_move_failed(error: &str) => ("Could not move tab: {error}", "タブを移動できませんでした: {error}", "Не удалось переместить вкладку: {error}"),
    dragged_media_open_failed(error: &str) => ("Could not open dragged media: {error}", "ドラッグしたメディアを開けませんでした: {error}", "Не удалось открыть перетащенный медиафайл: {error}"),
    moved_file(path: &str) => ("File moved: {path}", "ファイルを移動しました: {path}", "Файл перемещён: {path}"),
    copied_source_retained(path: &str) => ("A copy was created at {path}; the original could not be removed and remains open.", "コピーを作成しました: {path}。元ファイルを削除できなかったため、元ファイルを開いたままにしています。", "Создана копия: {path}; исходный файл не удалось удалить, и он остаётся открытым."),
    delete_preference_failed(message: &str, error: &str) => ("{message} The confirmation preference could not be saved: {error}", "{message} 削除確認の設定を保存できませんでした: {error}", "{message} Не удалось сохранить настройку подтверждения: {error}"),
    open_failed(path: &str, error: &str) => ("Could not open {path}: {error}", "開けませんでした: {path}: {error}", "Не удалось открыть {path}: {error}"),
    unsupported_media(path: &str) => ("Unsupported media: {path}", "未対応のメディアです: {path}", "Неподдерживаемый медиафайл: {path}"),
    duration_worker_failed(error: &str) => ("Duration worker unavailable: {error}", "メディアの長さを取得する処理を開始できません: {error}", "Поток определения длительности недоступен: {error}"),
    no_folder_media(folder: &str) => ("No supported media in {folder}", "対応するメディアがありません: {folder}", "В папке {folder} нет поддерживаемых медиафайлов"),
    no_parent_folder() => ("No parent folder", "親フォルダーがありません", "Нет родительской папки"),
    no_child_folder(folder: &str) => ("No child folders in {folder}", "子フォルダーがありません: {folder}", "В папке {folder} нет вложенных папок"),
    no_sibling_folder() => ("No other folders at this level", "同じ階層にほかのフォルダーがありません", "На этом уровне нет других папок"),
    no_child_folder_media(folder: &str) => ("No supported media in child folders of {folder}", "子フォルダーに対応するメディアがありません: {folder}", "Во вложенных папках {folder} нет поддерживаемых медиафайлов"),
    no_sibling_folder_media(folder: &str) => ("No supported media in other folders in {folder}", "ほかのフォルダーに対応するメディアがありません: {folder}", "В других папках внутри {folder} нет поддерживаемых медиафайлов"),
    folder_navigation_unavailable(folder: &str) => ("Could not search folders in {folder}", "フォルダーを検索できませんでした: {folder}", "Не удалось выполнить поиск папок в {folder}"),
    revealed_file(path: &str) => ("Selected in Explorer: {path}", "エクスプローラーで選択しました: {path}", "Выбрано в Проводнике: {path}"),
    reveal_failed(error: &str) => ("Could not reveal file: {error}", "エクスプローラーでファイルを表示できませんでした: {error}", "Не удалось показать файл в Проводнике: {error}"),
    copied_image(width: u32, height: u32) => ("Copied image {width} × {height} px", "画像をコピーしました {width} × {height} px", "Скопировано изображение {width} × {height} px"),
    image_copy_failed(error: &str) => ("Could not copy image: {error}", "画像をコピーできませんでした: {error}", "Не удалось скопировать изображение: {error}"),
    duration_failed(error: &str) => ("Duration unavailable: {error}", "メディアの長さを取得できません: {error}", "Длительность недоступна: {error}"),
    shown_waveform_track(track: usize) => ("Waveform: A{track}", "表示波形: A{track}", "Форма волны: A{track}"),
    waveform_failed(error: &str) => ("Waveform unavailable: {error}", "波形を取得できません: {error}", "Форма волны недоступна: {error}"),
    window_action_failed(error: &str) => ("Could not perform window action: {error}", "ウィンドウ操作を実行できませんでした: {error}", "Не удалось выполнить действие с окном: {error}"),
    shortcuts_reload_failed(error: &str) => ("Shortcut reload failed: {error}", "ショートカットを再読み込みできませんでした: {error}", "Ошибка перезагрузки сочетаний клавиш: {error}"),
    image_copy_start_failed(error: &str) => ("Could not start image copy: {error}", "画像のコピーを開始できませんでした: {error}", "Не удалось запустить копирование изображения: {error}"),
    listening_volume_step(step: u8) => ("Listening volume step: {step}%", "再生音量の調整幅: {step}%", "Шаг громкости прослушивания: {step}%"),
    cropped_size(width: u32, height: u32) => ("Crop {width} × {height} px (source unchanged)", "{width} × {height} pxに切り抜きました（元ファイルは変更していません）", "Обрезка {width} × {height} px (источник не изменён)"),
    preview_cache_failed(error: &str) => ("preview cache I/O failed: {error}", "プレビューキャッシュの読み書きに失敗しました: {error}", "Ошибка ввода-вывода кэша предпросмотра: {error}"),
    preview_image_decode_failed(error: &str) => ("could not decode generated preview: {error}", "生成したプレビューを読み込めません: {error}", "Не удалось декодировать сгенерированный предпросмотр: {error}"),
    preview_start_failed(program: &str, error: &str) => ("could not start {program}: {error}", "{program}を起動できません: {error}", "Не удалось запустить {program}: {error}"),
    preview_generate_failed(error: &str) => ("FFmpeg preview generation failed: {error}", "FFmpegのプレビュー生成に失敗しました: {error}", "Ошибка создания предпросмотра через FFmpeg: {error}"),
    preview_input_failed(error: &str) => ("preview input preparation failed: {error}", "プレビューの入力を準備できません: {error}", "Ошибка подготовки входных данных для предпросмотра: {error}"),
    image_resample_reason(error: &str) => ("Could not resample image: {error}", "画像を再サンプリングできません: {error}", "Не удалось изменить размер изображения: {error}"),
    image_resample_failed(error: &str) => ("Could not resample image: {error}. Undo to restore the previous edit.", "画像を再サンプリングできませんでした: {error}。「元に戻す」で前の編集状態に戻せます。", "Не удалось изменить размер изображения: {error}. Нажмите «Отменить», чтобы вернуть предыдущее изменение."),
    speed_duration_limits(min: f64, max: f64) => ("Speed must be between {min:.3}% and {max:.3}%.", "速度は{min:.3}%から{max:.3}%の範囲で指定してください。", "Скорость должна быть в диапазоне от {min:.3}% до {max:.3}%."),
    preview_rate(rate: f32) => ("Playback speed {rate:.2}\u{00d7}", "\u{518d}\u{751f}\u{901f}\u{5ea6} {rate:.2}\u{00d7}", "Скорость воспроизведения {rate:.2}\u{00d7}"),
    rate_edited(rate: f32) => ("Rate {rate:.2}× · playback and export (source unchanged)", "速度 {rate:.2}× · 再生と書き出しに適用（元ファイルは変更していません）", "Скорость {rate:.2}× · воспроизведение и экспорт (источник не изменён)"),
    trim_edited(start: &str, end: &str) => ("Trim {start} – {end} · playback and export", "トリミング {start} – {end} · 再生と書き出しに適用", "Обрезка {start} – {end} · воспроизведение и экспорт"),
    exported_file(prefix: &str, path: &str, encoder: &str) => ("{prefix} {path} ({encoder} encode)", "{prefix} {path}（{encoder}エンコード）", "{prefix} {path} ({encoder} режим кодирования)"),
    selection_rectangle(x: u32, y: u32, width: u32, height: u32) => ("Selection(XY:{x},{y} · {width}×{height}px)", "選択範囲(XY:{x},{y} · {width}×{height}px)", "Выделение(XY:{x},{y} · {width}×{height}px)"),
    detach_failed(error: &str) => ("Could not detach tab: {error}", "タブを別のウィンドウに移動できませんでした: {error}", "Не удалось отсоединить вкладку: {error}"),
    new_window_failed(error: &str) => ("Could not open new window: {error}", "新しいウィンドウを開けませんでした: {error}", "Не удалось открыть новое окно: {error}"),
    reading_drag_failed(error: &str) => ("Could not start reading drag: {error}", "読書モードのドラッグ操作を開始できませんでした: {error}", "Не удалось начать перетаскивание в режиме чтения: {error}"),
    image_load_failed(error: &str) => ("Could not load image: {error}", "画像を読み込めませんでした: {error}", "Не удалось загрузить изображение: {error}"),
    reading_pages_failed(count: usize, errors: &str) => ("Could not load {count} reading page(s): {errors}", "読書ページを{count}件読み込めませんでした: {errors}", "Не удалось загрузить страницы чтения ({count}): {errors}"),
    playback_failed(error: &str) => ("Could not play media: {error}", "メディアを再生できませんでした: {error}", "Не удалось воспроизвести медиафайл: {error}"),
    last_opened(date: &str) => ("Last opened: {date}", "最後に開いた日: {date}", "Последнее открытие: {date}"),
    shortcuts_file(path: &str) => ("Shortcuts: {path}", "ショートカット設定: {path}", "Сочетания клавиш: {path}"),
    status_zoom(value: &str) => ("{value} zoom", "表示倍率 {value}", "Масштаб {value}"),
    status_reduction(zoom: &str, reduction: &str) => ("{zoom}. {reduction}", "{zoom}。{reduction}", "{zoom}. {reduction}"),
    status_speed(value: &str) => ("Speed {value}", "再生速度 {value}", "Скорость {value}"),
    source_frame_rate(value: &str) => ("Source frame rate: {value} (stream-reported; independent of playback speed)", "元のフレームレート: {value}（ストリームの値。再生速度には依存しません）", "Частота кадров источника: {value} (по данным потока; не зависит от скорости воспроизведения)"),
    status_pixels(value: &str) => ("{value} pixels", "{value} ピクセル", "{value} пиксели"),
    status_frames(count: usize) => ("{count} frames", "{count}フレーム", "{count} кадры"),
    status_animation_frames(count: usize) => ("{count} animation frames", "アニメーションのフレーム数: {count}", "{count} анимация кадры"),
    status_modified(value: &str) => ("Modified (local): {value}", "更新日時（ローカル）: {value}", "Изменён (локально): {value}"),
    adjustment_focus(label: &str, value: &str) => ("{label}: {value} · Left/Right adjust", "{label}: {value} · ←／→で調整", "{label}: {value} · настройка стрелками ←/→"),
    timeline_length(value: &str) => ("Length {value}", "長さ {value}", "Длина {value}"),
    timeline_gain(value: f64) => ("Gain {value:+.1} dB", "ゲイン {value:+.1} dB", "Усиление {value:+.1} дБ"),
    preview_unavailable(error: &str) => ("\nPreview unavailable: {error}", "\nプレビューを表示できません: {error}", "\nПредпросмотр недоступен: {error}"),
    mute_named_tab(name: &str) => ("Mute tab: {name}", "タブをミュート: {name}", "Отключить звук вкладки: {name}"),
    unmute_named_tab(name: &str) => ("Unmute tab: {name}", "タブのミュートを解除: {name}", "Включить звук вкладки: {name}"),
    reading_pages(pages_hint: &str, pages: usize) => ("{pages_hint}Reading {pages}", "{pages_hint}読書 {pages}ページ", "{pages_hint}Чтение {pages}"),
    reading_first(first_hint: &str, first: usize) => ("{first_hint}first {first}", "{first_hint}先頭 {first}ページ", "{first_hint}первая {first}"),
    calendar_month(name: &str, year: u16) => ("{name} {year}", "{year}年{name}", "{name} {year}"),
    preparation_elapsed(phase: &str, time: &str) => ("{phase} · elapsed {time}", "{phase} · 経過時間 {time}", "{phase} · прошло {time}"),
    tab_label(title: &str) => ("{title} tab", "{title} タブ", "Вкладка {title}"),
    close_title(title: &str) => ("Close {title}", "{title}を閉じる", "Закрыть {title}"),
    close_tab(title: &str) => ("Close tab: {title}", "タブを閉じる: {title}", "Закрыть вкладку: {title}"),
    file_search_summary(shown: usize, matches: u64, skipped: u64) => ("Showing {shown} of {matches} matches; {skipped} entries skipped", "{matches}件中{shown}件を表示、{skipped}件をスキップ", "Показано {shown} из {matches} совпадений; пропущено записей: {skipped}"),
    file_search_help(summary: &str) => ("{summary}\nUnreadable entries, links/junctions and folders deeper than 128 levels are skipped. Refine the query to narrow results.", "{summary}\n読み取れない項目、リンク／ジャンクション、128階層より深いフォルダーはスキップします。検索語を追加して結果を絞り込んでください。", "{summary}\nНечитаемые записи, ссылки/точки соединения и папки глубже 128 уровней пропускаются. Уточните запрос, чтобы сузить результаты."),
    dialog_thread_failed(error: &str) => ("the file-dialog thread could not start: {error}", "ファイルダイアログの処理を開始できませんでした: {error}", "Не удалось запустить поток диалога выбора файла: {error}"),
    dialog_windows_failed(error: &str) => ("Windows file dialog failed: {error}", "Windowsのファイルダイアログでエラーが発生しました: {error}", "Ошибка диалога выбора файла в Windows: {error}"),
    dialog_invalid_path(error: &str) => ("Windows returned an invalid UTF-16 path: {error}", "Windowsが返したパスの文字情報が不正です（UTF-16）: {error}", "Windows вернула некорректный путь в UTF-16: {error}"),
    dialog_export_failed(error: &str) => ("Could not prepare export formats: {error}", "書き出し形式を準備できませんでした: {error}", "Не удалось подготовить форматы экспорта: {error}"),
    native_recent_files(images: usize, videos: usize, audio: usize, other: usize) => ("Images: {images}   Videos: {videos}   Audio: {audio}   Other files: {other}", "画像 {images} 件、動画 {videos} 件、音声 {audio} 件、その他のファイル {other} 件", "Изображения: {images}   Видео: {videos}   Аудио: {audio}   Другие файлы: {other}"),
    native_recent_counts(files: &str, folders: usize, resumes: usize, positions: usize) => ("{files}\nRecent folders: {folders}\nVideo resume records: {resumes} ({positions} with a saved position)", "{files}\n最近開いたフォルダー {folders} 件\n動画の再開履歴 {resumes} 件（再生位置の記録あり {positions} 件）", "{files}\nНедавние папки: {folders}\nЗаписи о возобновлении видео: {resumes} ({positions} с сохранённой позицией)"),
    native_delete(path: &str, retained: &str) => ("{path}\n\nThe file will be moved to the Recycle Bin.{retained}", "{path}\n\nこのファイルをごみ箱へ移動します。{retained}", "{path}\n\nФайл будет перемещён в корзину.{retained}"),
    native_about_title(version: &str) => ("towavue / Version {version}", "towavue / バージョン {version}", "towavue / Версия {version}"),
    native_about_content(license: &str) => ("Windows media viewer created by <a href=\"author\">sheeta</a>\n\n<a href=\"repository\">GitHub</a> · <a href=\"website\">Website</a>\n\n{license}. Provided without warranty.", "<a href=\"author\">sheeta</a>が制作したWindows用メディアビューアー\n\n<a href=\"repository\">GitHub</a> · <a href=\"website\">ウェブサイト</a>\n\n{license}。無保証で提供されます。", "Медиапросмотрщик для Windows, созданный <a href=\"author\">sheeta</a>\n\n<a href=\"repository\">GitHub</a> · <a href=\"website\">Сайт</a>\n\n{license}. Предоставляется без гарантий."),
    native_extension_mismatch(format: &str) => ("The filename extension does not match {format}. Change the filename extension or select the matching file type.", "ファイル名の拡張子が{format}と一致しません。拡張子を変更するか、一致するファイル形式を選択してください。", "Расширение имени файла не соответствует {format}. Измените расширение файла или выберите соответствующий тип файла."),
    native_update_notice(version: &str, failed: &str) => ("Version {version} is downloaded and ready to install.{failed}\n\nInstallation can take several minutes. towavue will close and reopen automatically.", "バージョン{version}をダウンロードしました。インストールできます。{failed}\n\nインストールには数分かかる場合があります。towavueは自動で終了し、起動し直します。", "Версия {version} загружена и готова к установке.{failed}\n\nУстановка может занять несколько минут. towavue закроется и откроется автоматически."),
    native_recovery(error: &str) => ("Graphics could not be restored.\n\n{error}\n\nRetry: restore graphics at the saved playback position.\nCancel: keep all edits. Press Alt+F4 afterward to export or close.", "描画を復元できませんでした。\n\n{error}\n\n再試行：保存した再生位置で描画を復元します。\nキャンセル：すべての編集を保持します。その後Alt+F4を押すと、書き出しまたは終了を選択できます。", "Не удалось восстановить графику.\n\n{error}\n\nПовторить: восстановить графику на сохранённой позиции воспроизведения.\nОтмена: сохранить все изменения. После этого нажмите Alt+F4, чтобы экспортировать или закрыть."),
    native_save_guard(name: &str, save: &str) => ("{name}\n\n{save} Cancel keeps your edits and stops this action.", "{name}\n\n{save} キャンセルすると、編集内容を保持してこの操作を取り消します。", "{name}\n\n{save} «Отмена» сохранит ваши изменения и остановит это действие."),
    native_export_error(error: &str) => ("Export failed. Your edits are retained.\n\n{error}", "書き出しに失敗しました。編集内容は保持されています。\n\n{error}", "Экспорт не удался. Ваши изменения не потеряны.\n\n{error}"),
    about_failed(error: &str) => ("Could not show About: {error}", "アプリ情報を表示できませんでした: {error}", "Не удалось показать окно «О программе»: {error}"),
    link_failed(error: &str) => ("Could not open link: {error}", "リンクを開けませんでした: {error}", "Не удалось открыть ссылку: {error}"),
    update_notice_failed(error: &str) => ("Could not show the update notification: {error}", "更新通知を表示できませんでした: {error}", "Не удалось показать уведомление об обновлении: {error}"),
    confirmation_failed(error: &str) => ("Could not show the confirmation; edits kept: {error}", "確認を表示できませんでした。編集内容は保持されています: {error}", "Не удалось показать подтверждение; изменения не потеряны: {error}"),
    language_save_failed(error: &str) => ("Could not save the language: {error}", "表示言語を保存できませんでした: {error}", "Не удалось сохранить язык: {error}"),
    rotation_drag(angle: f32, help: &str) => ("Rotation: {angle:.1} degrees · {help}", "回転: {angle:.1}度 · {help}", "Поворот: {angle:.1}° · {help}"),
    rotation_drag_invalid(error: &str) => ("{error} · Preview unchanged; release cancels", "{error} · プレビューは変更しません。離すとキャンセル", "{error} · Предпросмотр не изменён; отпускание отменяет"),
    rotation_cancelled(error: &str) => ("Rotation cancelled: {error}", "回転をキャンセルしました: {error}", "Поворот отменён: {error}"),
    png_keyword(keyword: &str) => ("PNG keyword: {keyword}", "PNGのキーワード: {keyword}", "Ключевое слово PNG: {keyword}"),
    xmp_property(format: &str, property: &str) => ("{format} XMP property: {property}", "{format}のXMPプロパティ: {property}", "{format} XMP свойство: {property}"),
    metadata_read_failed(error: &str) => ("Could not read metadata: {error}", "メタデータを読み取れませんでした: {error}", "Не удалось прочитать метаданные: {error}"),
    pixel_size(width: u32, height: u32) => ("{width} × {height} px", "{width} × {height} px", "{width} × {height} px"),
    animation_resize_budget(frames: usize) => ("All {frames} animation frames must fit within 512 MiB.", "アニメーションの全{frames}フレームを512 MiB以内に収めてください。", "Все кадры анимации ({frames} шт.) должны уместиться в 512 MiB."),
    loudness_summary(integrated: f64, peak: f64) => ("{integrated:.1} LUFS / max {peak:.1} dBTP", "{integrated:.1} LUFS / 最大 {peak:.1} dBTP", "{integrated:.1} LUFS / макс. {peak:.1} dBTP"),
    next_audio_export(options: &str) => ("Next export: {options}. Playback and edits unchanged.", "次回の書き出し: {options}。再生と編集内容は変更しません。", "Следующий экспорт: {options}. Воспроизведение и изменения не затронуты."),
    release_menu(menu: &str) => ("Release to open the {menu} menu", "離すと「{menu}」メニューを開きます", "Отпустите, чтобы открыть меню {menu}"),
    also_used_by(commands: &str) => ("Also used by: {commands}", "同じキーを使用: {commands}", "Также используется: {commands}"),
    configure_keybinding(command: &str) => ("Configure keybinding: {command}", "キー割り当てを設定: {command}", "Настроить сочетание клавиш: {command}"),
    remove_recent_command(command: &str) => ("Remove {command} from Recently Used", "「{command}」を最近使用した履歴から削除", "Удалить {command} из недавно использованных"),
}

#[test]
fn templates_share_wording_independent_of_placeholder_names() {
    let mut seen = std::collections::HashMap::new();
    for &(name, template) in TEMPLATES {
        let mut literal = String::new();
        let mut chars = template.chars();
        while let Some(ch) = chars.next() {
            if ch == '{' {
                chars.by_ref().find(|&c| c == '}');
                literal.push('#');
            } else if ch.is_alphanumeric() {
                literal.extend(ch.to_lowercase());
            }
        }
        if literal.chars().any(char::is_alphanumeric)
            && let Some(previous) = seen.insert(literal, name)
        {
            panic!("Check for duplicate templates: {previous} and {name}");
        }
    }
}
