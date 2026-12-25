import { DownloadFluid } from "./DownloadFluid";
import { installerUrl } from "../site/config.mjs";

export function DownloadLink({ content, compact = false }) {
  function trackDownload(event) {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    // Match monapad's click event; analytics must never block the download.
    try {
      if (typeof window.gtag === "function") {
        window.gtag("event", "download_click", {
          event_category: "Download",
          event_label: "Windows Setup",
        });
      }
    } catch { /* Continue if a browser extension or tag blocks analytics. */ }
  }

  return (
    <a className={`button app-download${compact ? " button-sm" : " button-fluid"}`} href={installerUrl} onClick={trackDownload}>
      {!compact && <DownloadFluid />}
      <span className="download-label">{compact ? content.download : content.downloadWindows}</span>
    </a>
  );
}
