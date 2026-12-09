//! Spanish templates; English is the fallback for any omitted entry.

pub fn folder_watch_windows_failed(detail: &str) -> String {
    format!("Error en la supervisión de carpetas de Windows: {detail}")
}

pub fn folder_watch_thread_failed(detail: &str) -> String {
    format!("No se pudo iniciar el subproceso de supervisión de carpetas: {detail}")
}

pub fn missing_media_helper(path: &str) -> String {
    format!("Falta el componente auxiliar de medios requerido: {path}")
}

pub fn missing_license_guide(path: &str) -> String {
    format!("No se encontraron las licencias y el código fuente incluidos. Se esperaba: {path}")
}

pub fn frame_image_unexpected(
    actual_width: u32,
    actual_height: u32,
    actual_format: &str,
    expected_width: u32,
    expected_height: u32,
    expected_format: &str,
) -> String {
    format!(
        "fotograma editado inesperado: {actual_width}x{actual_height} {actual_format}, se esperaba {expected_width}x{expected_height} {expected_format}"
    )
}

pub fn metadata_source_xmp(format: &str) -> String {
    format!("{format} XMP")
}

pub fn metadata_source_xmp_language(format: &str, tag: &str) -> String {
    format!("{format} XMP ({tag})")
}

pub fn metadata_source_xmp_creator(format: &str, creator: usize) -> String {
    format!("{format} XMP (creador {creator})")
}

pub fn export_jpeg_validation(status: &str, detail: &str) -> String {
    format!("Error en la validación de decodificación JPEG ({status}): {detail}")
}

pub fn export_process_exit(status: &str) -> String {
    format!("el proceso terminó con {status}")
}

pub fn export_metadata_not_retained(field: &str) -> String {
    format!(
        "El formato de salida no conservó los metadatos '{field}' solicitados; el destino existente no se modificó"
    )
}

pub fn export_geometry_changed(
    operation: &str,
    expected_size: (u32, u32),
    expected_aspect: f32,
    size: (u32, u32),
    aspect: f32,
) -> String {
    format!(
        "La entrada de {operation} cambió: se esperaba {expected_size:?} SAR {expected_aspect}, se encontró {size:?} SAR {aspect}"
    )
}

pub fn export_loudness_refused(
    target_integrated: f64,
    tolerance: f64,
    target_peak: f64,
    attempts: usize,
    measured_integrated: f64,
    measured_peak: f64,
) -> String {
    format!(
        "El audio codificado no alcanzó {target_integrated:.1} LUFS (+/-{tolerance:.1} LU) / máximo {target_peak:.1} dBTP tras {attempts} intentos: se midió {measured_integrated:.2} LUFS / {measured_peak:.2} dBTP; no se publicó nada"
    )
}

pub fn export_animation_preparation(error: &str) -> String {
    format!("Error al preparar los fotogramas de la animación: {error}")
}

pub fn export_millisecond_delay(delay: u32, format: &str, alternative: &str) -> String {
    format!(
        "El retardo de fotogramas de {delay} ms no se puede representar con exactitud en {format}; use la salida {alternative}"
    )
}

pub fn export_exact_delay(format: &str, alternative: &str) -> String {
    format!(
        "El retardo de fotogramas no se puede representar con exactitud en {format}; use la salida {alternative}"
    )
}

pub fn export_xmp_unsupported_field(field: &str) -> String {
    format!(
        "'{field}' no es compatible; XMP admite actualmente Title, Artist, Album, Composer, Genre, Date, Track, Comment y Copyright"
    )
}

pub fn avif_duplicate_box(kind: &str) -> String {
    format!("caja {kind} duplicada")
}

pub fn export_sequence_child(child: &str, parent: &str) -> String {
    format!("elemento hijo inesperado {child} en la secuencia {parent}")
}

pub fn recovery_original_retained(error: &str, directory: &str) -> String {
    format!("{error}; documento original conservado en {directory}")
}

pub fn audio_tempo_failed(error: &str) -> String {
    format!("Error en el procesamiento del tempo del audio: {error}")
}

pub fn audio_unsupported_format(rate: u32, channels: u16) -> String {
    format!("formato de audio no compatible: {rate} Hz, {channels} canales")
}

pub fn audio_wasapi_failed(error: &str) -> String {
    format!("Error en la salida de audio WASAPI: {error}")
}

pub fn playback_probe_failed(error: &str) -> String {
    format!("Error al inspeccionar el medio: {error}")
}

pub fn playback_audio_failed(error: &str) -> String {
    format!("Error en la salida de audio: {error}")
}

pub fn playback_thread_failed(error: &str) -> String {
    format!("No se pudo iniciar el subproceso de decodificación: {error}")
}

pub fn background_pipeline_recovery_failed(error: &str) -> String {
    format!("Error al recuperar el pipeline en segundo plano: {error}")
}

pub fn render_d3d11(error: &str) -> String {
    format!("Error en D3D11: {error}")
}

pub fn render_device_removed(error: &str) -> String {
    format!("El dispositivo D3D11 fue eliminado: {error}")
}

pub fn graphics_device_recovery_failed(error: &str) -> String {
    format!("Error al recuperar el dispositivo D3D11: {error}")
}

pub fn graphics_surface_recovery_failed(error: &str) -> String {
    format!("Error al recuperar la superficie D3D11: {error}")
}

pub fn graphics_pipeline_recovery_failed(error: &str) -> String {
    format!("Error al recuperar el pipeline D3D11: {error}")
}

pub fn detailed_waveform_failed(error: &str) -> String {
    format!("Forma de onda detallada no disponible: {error}")
}

pub fn update_http_status(status: u32) -> String {
    format!("El servidor de actualizaciones devolvió HTTP {status}")
}

pub fn helper_setup_exit(code: i32) -> String {
    format!("El instalador terminó con el código {code}.")
}

pub fn update_helper_exited(status: &str, detail: &str) -> String {
    format!(
        "El componente auxiliar de actualización finalizó antes de estar listo ({status}): {detail}"
    )
}

pub fn update_unavailable(error: &str) -> String {
    format!("Actualización no disponible: {error}")
}

pub fn language_restart_failed(error: &str) -> String {
    format!(
        "towavue no pudo reiniciarse: {error}\nInicie towavue manualmente para aplicar el idioma guardado."
    )
}

pub fn image_open_failed(error: &str) -> String {
    format!("No se pudo abrir la imagen: {error}")
}

pub fn image_decode_failed(error: &str) -> String {
    format!("No se pudo decodificar la imagen: {error}")
}

pub fn gif_decode_failed(error: &str) -> String {
    format!("No se pudo decodificar el GIF: {error}")
}

pub fn ffmpeg_image_decode_failed(error: &str) -> String {
    format!("FFmpeg no pudo decodificar la imagen: {error}")
}

pub fn avif_decode_failed(error: &str) -> String {
    format!("No se pudo decodificar el AVIF: {error}")
}

pub fn png_decode_failed(error: &str) -> String {
    format!("No se pudo decodificar el PNG: {error}")
}

pub fn apng_encode_failed(error: &str) -> String {
    format!("No se pudieron codificar los fotogramas APNG de exportación: {error}")
}

pub fn frame_extract_failed(error: &str) -> String {
    format!("No se pudo extraer el fotograma de video: {error}")
}

pub fn ffmpeg_decode_failed(error: &str) -> String {
    format!("Error en FFmpeg: {error}")
}

pub fn hardware_decode_unavailable(error: &str) -> String {
    format!("D3D11VA no está disponible: {error}")
}

pub fn decode_worker_start_failed(error: &str) -> String {
    format!("No se pudo iniciar un trabajador de decodificación: {error}")
}

pub fn image_texture_limit(limit: usize) -> String {
    format!(
        "Las dimensiones de la imagen superan el límite de textura de {limit}px de este dispositivo gráfico"
    )
}

pub fn file_preview(path: &str) -> String {
    format!("Vista previa: {path}")
}

pub fn tab_metadata_unavailable(error: &str) -> String {
    format!("Metadatos de la pestaña no disponibles: {error}")
}

pub fn recent_files_unavailable(error: &str) -> String {
    format!("Archivos recientes no disponibles: {error}")
}

pub fn command_history_unavailable(error: &str) -> String {
    format!("Historial de comandos no disponible: {error}")
}

pub fn file_search_folder_failed(error: &str) -> String {
    format!("No se puede buscar en esta carpeta: {error}")
}

pub fn export_start_failed(error: &str) -> String {
    format!("No se pudo iniciar la exportación con FFmpeg: {error}")
}

pub fn ffmpeg_export_failed(error: &str) -> String {
    format!("Error en la exportación de FFmpeg: {error}")
}

pub fn export_output_failed(error: &str) -> String {
    format!("No se pudo preparar ni publicar la exportación: {error}")
}

pub fn file_operation_failed(error: &str) -> String {
    format!("Error en la operación de archivo: {error}")
}

pub fn windows_file_operation_failed(error: &str) -> String {
    format!("Error en la operación de archivo de Windows: {error}")
}

pub fn file_deletion_recovery(message: &str, directory: &str) -> String {
    format!(
        "No se pudo eliminar el archivo y no se pudo verificar el origen original: {message}; directorio de archivos conservados: {directory}"
    )
}

pub fn source_save_failed(error: &str) -> String {
    format!("Error al guardar el origen: {error}")
}

pub fn source_replacement_recovery(message: &str, directory: &str) -> String {
    format!(
        "La sustitución del origen requiere recuperación: {message}; archivos preservados: {directory}"
    )
}

pub fn configuration_missing_equals(file: &str, line: usize) -> String {
    format!("Falta '=' en la línea {line} de {file}")
}

pub fn configuration_unknown_command(file: &str, line: usize) -> String {
    format!("comando desconocido en la línea {line} de {file}")
}

pub fn configuration_invalid_shortcut(line: usize) -> String {
    format!("atajo no válido en la línea {line} de shortcuts.conf")
}

pub fn configuration_fallback(details: &str, file_menu: &str, reload: &str) -> String {
    format!(
        "Se están usando los valores integrados para los siguientes ajustes. Los archivos de configuración existentes no se han modificado.\n\n{details}\n\nCorrija estos archivos y luego elija {file_menu} > {reload} en el menú de towavue."
    )
}

pub fn selection_edge_focus(label: &str, value: u32) -> String {
    format!("{label}: {value} · Las flechas ajustan")
}

pub fn track_duration_suffix(time: &str) -> String {
    format!(" · Duración {time}")
}

pub fn preview_near(time: &str) -> String {
    format!("Vista previa cerca de {time}")
}

pub fn seek_preview_unavailable(time: &str) -> String {
    format!("{time} · Sin vista previa")
}

pub fn audio_order_failed(error: &str) -> String {
    format!("Orden de audio no disponible: {error}")
}

pub fn frame_step_failed(error: &str) -> String {
    format!("Paso de fotograma: {error}")
}

pub fn hold_speed_progress(progress: u8, target: &str, hint: &str) -> String {
    format!("2× · {progress}% para fijar {target}{hint}")
}

pub fn image_paste_failed(error: &str) -> String {
    format!("No se pudo pegar la imagen: {error}")
}

pub fn view_preference_failed(error: &str) -> String {
    format!("No se pudieron restaurar ni guardar los ajustes: {error}")
}

pub fn playback_volume_save_failed(error: &str) -> String {
    format!("No se pudo guardar el volumen de reproducción: {error}")
}

pub fn video_resume_failed(error: &str) -> String {
    format!("Reanudación de video no disponible: {error}")
}

pub fn video_position_save_failed(error: &str) -> String {
    format!("No se pudo guardar la posición del video: {error}")
}

pub fn video_positions_clear_failed(error: &str) -> String {
    format!("No se pudieron borrar las posiciones de video: {error}")
}

pub fn selected_aspect(x: u32, y: u32, width: u32, height: u32) -> String {
    format!("Selección {x}:{y} ({width} x {height} píxeles)")
}

pub fn saved_file(path: &str) -> String {
    format!("Guardado {path}")
}

pub fn track_drag_failed(error: &str) -> String {
    format!("No se pudo iniciar el arrastre de la pista: {error}")
}

pub fn video_export_quality(label: &str) -> String {
    format!("Calidad de exportación de video: {label}")
}

pub fn tab_move_failed(error: &str) -> String {
    format!("No se pudo mover la pestaña: {error}")
}

pub fn dragged_media_open_failed(error: &str) -> String {
    format!("No se pudo abrir el medio arrastrado: {error}")
}

pub fn moved_file(path: &str) -> String {
    format!("Archivo movido: {path}")
}

pub fn copied_source_retained(path: &str) -> String {
    format!("Se creó una copia en {path}; no se pudo eliminar el original y sigue abierto.")
}

pub fn delete_preference_failed(message: &str, error: &str) -> String {
    format!("{message} No se pudo guardar la preferencia de confirmación: {error}")
}

pub fn open_failed(path: &str, error: &str) -> String {
    format!("No se pudo abrir {path}: {error}")
}

pub fn unsupported_media(path: &str) -> String {
    format!("Medio no compatible: {path}")
}

pub fn duration_worker_failed(error: &str) -> String {
    format!("Trabajador de duración no disponible: {error}")
}

pub fn no_folder_media(folder: &str) -> String {
    format!("No hay medios compatibles en {folder}")
}

pub fn no_parent_folder() -> String {
    "No hay carpeta superior".to_string()
}

pub fn no_child_folder(folder: &str) -> String {
    format!("No hay subcarpetas en {folder}")
}

pub fn no_sibling_folder() -> String {
    "No hay otras carpetas en este nivel".to_string()
}

pub fn no_child_folder_media(folder: &str) -> String {
    format!("No hay medios compatibles en las subcarpetas de {folder}")
}

pub fn no_sibling_folder_media(folder: &str) -> String {
    format!("No hay medios compatibles en otras carpetas de {folder}")
}

pub fn folder_navigation_unavailable(folder: &str) -> String {
    format!("No se pudieron buscar carpetas en {folder}")
}

pub fn revealed_file(path: &str) -> String {
    format!("Seleccionado en el Explorador: {path}")
}

pub fn reveal_failed(error: &str) -> String {
    format!("No se pudo mostrar el archivo en el Explorador: {error}")
}

pub fn copied_image(width: u32, height: u32) -> String {
    format!("Imagen copiada {width} × {height} px")
}

pub fn image_copy_failed(error: &str) -> String {
    format!("No se pudo copiar la imagen: {error}")
}

pub fn duration_failed(error: &str) -> String {
    format!("Duración no disponible: {error}")
}

pub fn shown_waveform_track(track: usize) -> String {
    format!("Forma de onda: A{track}")
}

pub fn waveform_failed(error: &str) -> String {
    format!("Forma de onda no disponible: {error}")
}

pub fn window_action_failed(error: &str) -> String {
    format!("No se pudo realizar la acción de ventana: {error}")
}

pub fn shortcuts_reload_failed(error: &str) -> String {
    format!("Error al recargar los atajos: {error}")
}

pub fn image_copy_start_failed(error: &str) -> String {
    format!("No se pudo iniciar la copia de la imagen: {error}")
}

pub fn listening_volume_step(step: u8) -> String {
    format!("Paso de volumen de escucha: {step}%")
}

pub fn cropped_size(width: u32, height: u32) -> String {
    format!("Recorte {width} × {height} px (origen sin cambios)")
}

pub fn preview_cache_failed(error: &str) -> String {
    format!("Error de E/S de la caché de vista previa: {error}")
}

pub fn preview_image_decode_failed(error: &str) -> String {
    format!("No se pudo decodificar la vista previa generada: {error}")
}

pub fn preview_start_failed(program: &str, error: &str) -> String {
    format!("No se pudo iniciar {program}: {error}")
}

pub fn preview_generate_failed(error: &str) -> String {
    format!("Error al generar la vista previa con FFmpeg: {error}")
}

pub fn preview_input_failed(error: &str) -> String {
    format!("Error al preparar la entrada de vista previa: {error}")
}

pub fn image_resample_reason(error: &str) -> String {
    format!("No se pudo remuestrear la imagen: {error}")
}

pub fn image_resample_failed(error: &str) -> String {
    format!(
        "No se pudo remuestrear la imagen: {error}. Use Deshacer para restaurar la edición anterior."
    )
}

pub fn speed_duration_limits(min: f64, max: f64) -> String {
    format!("La velocidad debe estar entre {min:.3}% y {max:.3}%.")
}

pub fn preview_rate(rate: f32) -> String {
    format!("Velocidad de reproducción {rate:.2}\u{00d7}")
}

pub fn rate_edited(rate: f32) -> String {
    format!("Velocidad {rate:.2}× · reproducción y exportación (origen sin cambios)")
}

pub fn trim_edited(start: &str, end: &str) -> String {
    format!("Recorte {start} – {end} · reproducción y exportación")
}

pub fn exported_file(prefix: &str, path: &str, encoder: &str) -> String {
    format!("{prefix} {path} (codificación {encoder})")
}

pub fn selection_rectangle(x: u32, y: u32, width: u32, height: u32) -> String {
    format!("Selección(XY:{x},{y} · {width}×{height}px)")
}

pub fn detach_failed(error: &str) -> String {
    format!("No se pudo desacoplar la pestaña: {error}")
}

pub fn new_window_failed(error: &str) -> String {
    format!("No se pudo abrir una ventana nueva: {error}")
}

pub fn reading_drag_failed(error: &str) -> String {
    format!("No se pudo iniciar el arrastre en modo lectura: {error}")
}

pub fn image_resample_notice(error: &str) -> String {
    format!(
        "No se pudo remuestrear la imagen: {error} · Use Deshacer para restaurar la edición anterior."
    )
}

pub fn image_load_failed(error: &str) -> String {
    format!("No se pudo cargar la imagen: {error}")
}

pub fn reading_pages_failed(count: usize, errors: &str) -> String {
    format!("No se pudieron cargar {count} página(s) de lectura: {errors}")
}

pub fn playback_failed(error: &str) -> String {
    format!("No se pudo reproducir el medio: {error}")
}

pub fn last_opened(date: &str) -> String {
    format!("Última apertura: {date}")
}

pub fn shortcuts_file(path: &str) -> String {
    format!("Atajos: {path}")
}

pub fn status_zoom(value: &str) -> String {
    format!("Zoom {value}")
}

pub fn status_reduction(zoom: &str, reduction: &str) -> String {
    format!("{zoom}. {reduction}")
}

pub fn status_speed(value: &str) -> String {
    format!("Velocidad {value}")
}

pub fn source_frame_rate(value: &str) -> String {
    format!(
        "Velocidad de fotogramas de origen: {value} (reportada por el flujo; independiente de la velocidad de reproducción)"
    )
}

pub fn status_pixels(value: &str) -> String {
    format!("{value} píxeles")
}

pub fn status_frames(count: usize) -> String {
    format!("{count} fotogramas")
}

pub fn status_animation_frames(count: usize) -> String {
    format!("{count} fotogramas de animación")
}

pub fn status_modified(value: &str) -> String {
    format!("Modificado (local): {value}")
}

pub fn time_focus(label: &str, time: &str) -> String {
    format!("{label}: {time} · ←/→ ajustan")
}

pub fn value_focus(label: &str, value: f64) -> String {
    format!("{label}: {value:.3} · ←/→ ajustan")
}

pub fn timeline_length(value: &str) -> String {
    format!("Duración {value}")
}

pub fn timeline_gain(value: f64) -> String {
    format!("Ganancia {value:+.1} dB")
}

pub fn preview_unavailable(error: &str) -> String {
    format!("\nVista previa no disponible: {error}")
}

pub fn mute_named_tab(name: &str) -> String {
    format!("Silenciar pestaña: {name}")
}

pub fn unmute_named_tab(name: &str) -> String {
    format!("Activar sonido de la pestaña: {name}")
}

pub fn reading_pages(pages_hint: &str, pages: usize) -> String {
    format!("{pages_hint}Lectura {pages}")
}

pub fn reading_first(first_hint: &str, first: usize) -> String {
    format!("{first_hint}inicio {first}")
}

pub fn calendar_month(name: &str, year: u16) -> String {
    format!("{name} de {year}")
}

pub fn preparation_elapsed(phase: &str, time: &str) -> String {
    format!("{phase} · transcurrido {time}")
}

pub fn tab_label(title: &str) -> String {
    format!("pestaña {title}")
}

pub fn close_title(title: &str) -> String {
    format!("Cerrar {title}")
}

pub fn close_tab(title: &str) -> String {
    format!("Cerrar pestaña: {title}")
}

pub fn file_search_summary(shown: usize, matches: u64, skipped: u64) -> String {
    format!("Mostrando {shown} de {matches} coincidencias; {skipped} entradas omitidas")
}

pub fn file_search_help(summary: &str) -> String {
    format!(
        "{summary}\nSe omiten las entradas ilegibles, los enlaces/enlaces de unión y las carpetas con más de 128 niveles. Refine la consulta para acotar los resultados."
    )
}

pub fn dialog_thread_failed(error: &str) -> String {
    format!("No se pudo iniciar el subproceso del cuadro de diálogo de archivos: {error}")
}

pub fn dialog_windows_failed(error: &str) -> String {
    format!("Error en el cuadro de diálogo de archivos de Windows: {error}")
}

pub fn dialog_invalid_path(error: &str) -> String {
    format!("Windows devolvió una ruta UTF-16 no válida: {error}")
}

pub fn dialog_export_failed(error: &str) -> String {
    format!("No se pudieron preparar los formatos de exportación: {error}")
}

pub fn native_recent_files(images: usize, videos: usize, audio: usize, other: usize) -> String {
    format!("Imágenes: {images}   Videos: {videos}   Audio: {audio}   Otros archivos: {other}")
}

pub fn native_recent_counts(
    files: &str,
    folders: usize,
    resumes: usize,
    positions: usize,
) -> String {
    format!(
        "{files}\nCarpetas recientes: {folders}\nRegistros de reanudación de video: {resumes} ({positions} con posición guardada)"
    )
}

pub fn native_delete(path: &str, retained: &str) -> String {
    format!("{path}\n\nEl archivo se moverá a la Papelera de reciclaje.{retained}")
}

pub fn native_about_title(version: &str) -> String {
    format!("towavue / Versión {version}")
}

pub fn native_about_content(license: &str) -> String {
    format!(
        "Visor de medios de Windows creado por <a href=\"author\">sheeta</a>\n\n<a href=\"repository\">GitHub</a> · <a href=\"website\">Sitio web</a>\n\n{license}. Se proporciona sin garantía."
    )
}

pub fn native_extension_mismatch(format: &str) -> String {
    format!(
        "La extensión del nombre de archivo no coincide con {format}. Cambie la extensión o seleccione el tipo de archivo correspondiente."
    )
}

pub fn native_update_notice(version: &str, failed: &str) -> String {
    format!(
        "La versión {version} se descargó y está lista para instalar.{failed}\n\nLa instalación puede tardar varios minutos. towavue se cerrará y se reabrirá automáticamente."
    )
}

pub fn native_recovery(error: &str) -> String {
    format!(
        "No se pudieron restaurar los gráficos.\n\n{error}\n\nReintentar: restaurar los gráficos en la posición de reproducción guardada.\nCancelar: conservar todas las ediciones. Pulse Alt+F4 después para exportar o cerrar."
    )
}

pub fn native_save_guard(name: &str, save: &str) -> String {
    format!("{name}\n\n{save} Cancelar conserva sus ediciones y detiene esta acción.")
}

pub fn native_export_error(error: &str) -> String {
    format!("Error en la exportación. Sus ediciones se conservaron.\n\n{error}")
}

pub fn about_failed(error: &str) -> String {
    format!("No se pudo mostrar Acerca de: {error}")
}

pub fn link_failed(error: &str) -> String {
    format!("No se pudo abrir el enlace: {error}")
}

pub fn update_notice_failed(error: &str) -> String {
    format!("No se pudo mostrar la notificación de actualización: {error}")
}

pub fn confirmation_failed(error: &str) -> String {
    format!("No se pudo mostrar la confirmación; ediciones conservadas: {error}")
}

pub fn language_save_failed(error: &str) -> String {
    format!("No se pudo guardar el idioma: {error}")
}

pub fn rotation_drag(angle: f32, help: &str) -> String {
    format!("Rotación: {angle:.1} grados · {help}")
}

pub fn rotation_drag_invalid(error: &str) -> String {
    format!("{error} · Vista previa sin cambios; soltar cancela")
}

pub fn rotation_cancelled(error: &str) -> String {
    format!("Rotación cancelada: {error}")
}

pub fn png_keyword(keyword: &str) -> String {
    format!("Palabra clave PNG: {keyword}")
}

pub fn xmp_property(format: &str, property: &str) -> String {
    format!("Propiedad XMP de {format}: {property}")
}

pub fn metadata_read_failed(error: &str) -> String {
    format!("No se pudieron leer los metadatos: {error}")
}

pub fn pixel_size(width: u32, height: u32) -> String {
    format!("{width} × {height} px")
}

pub fn animation_resize_budget(frames: usize) -> String {
    format!("Los {frames} fotogramas de la animación deben caber en 512 MiB.")
}

pub fn loudness_summary(integrated: f64, peak: f64) -> String {
    format!("{integrated:.1} LUFS / máx. {peak:.1} dBTP")
}

pub fn next_audio_export(options: &str) -> String {
    format!("Próxima exportación: {options}. Reproducción y ediciones sin cambios.")
}

pub fn release_menu(menu: &str) -> String {
    format!("Suelte para abrir el menú {menu}")
}

pub fn also_used_by(commands: &str) -> String {
    format!("También usado por: {commands}")
}

pub fn configure_keybinding(command: &str) -> String {
    format!("Configurar atajo: {command}")
}

pub fn remove_recent_command(command: &str) -> String {
    format!("Quitar {command} de Recientemente usados")
}
