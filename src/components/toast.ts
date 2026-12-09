// Clean top-right toast stack with accessible live region.

import { dismissToast, state } from "../state/store";
import { escapeHtml } from "../utils/format";
import { icons } from "../utils/icons";

export function renderToasts(container: HTMLElement): void {
  if (state.toasts.length === 0) {
    container.innerHTML = "";
    return;
  }

  container.innerHTML = state.toasts
    .map(
      (toast) => `
      <div class="toast toast--${toast.kind}" role="status" aria-live="polite">
        <div class="toast__content">
          <div class="toast__title">${escapeHtml(toast.title)}</div>
          <div class="toast__message">${escapeHtml(toast.message)}</div>
        </div>
        <button
          type="button"
          class="toast__close"
          data-dismiss-toast="${toast.id}"
          aria-label="Tutup notifikasi"
        >
          ${icons.close}
        </button>
      </div>`
    )
    .join("");

  container.querySelectorAll<HTMLButtonElement>("[data-dismiss-toast]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const id = Number(btn.dataset.dismissToast);
      if (Number.isFinite(id)) {
        dismissToast(id);
      }
    });
  });
}
