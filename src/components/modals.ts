// Interactive Modals (1:1 FigCraft Artboard 04):
// 1. Install & Smart Pre-Install Inspector (Variant -> Download/Progress -> 5-Tier Review -> Success + Hints)
// 2. Restore Vanilla + Stale Backup Restore Guard
// 3. Request Game Localization
// 4. Manual Folder Input (Browser Preview fallback)

import {
  cancelActiveInstallDownload,
  closeModal,
  confirmExecuteInstall,
  confirmRestoreVanilla,
  openExternalUrlAction,
  pushToast,
  setInstallWarnConfirmed,
  setSelectedInstallVariant,
  startPrepareInstall,
  state,
  submitGameRequestForm,
  submitManualFolderPath,
  updateRequestForm,
  type InstallModalState,
  type ManualFolderModalState,
  type RequestModalState,
  type RestoreModalState,
} from "../state/store";
import type { FileInspectionDetail } from "../types";
import {
  copyToClipboard,
  escapeHtml,
  extractCopyableCommand,
  formatBytes,
} from "../utils/format";
import { icons } from "../utils/icons";

function renderInstallModal(modal: InstallModalState): string {
  const { game, step } = modal;

  // Step 0: Variant Picker (e.g. Danganronpa Keyboard vs Gamepad)
  if (step === "variant") {
    const options = game.mod.variants
      .map((v) => {
        const selected = modal.selectedVariantId === v.id;
        return `
          <label class="variant-option ${selected ? "is-selected" : ""}">
            <input
              type="radio"
              name="mod-variant"
              value="${escapeHtml(v.id)}"
              ${selected ? "checked" : ""}
            />
            <span class="variant-option__title">${escapeHtml(v.label)}</span>
            <span class="variant-option__desc">${escapeHtml(v.description)}</span>
          </label>`;
      })
      .join("");

    return `
      <div class="modal-card" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
        <div class="modal-top">
          <div class="modal-context">
            <span class="badge badge--accent">Pilih Varian</span>
            <span class="modal-context__label">${escapeHtml(game.title)} · v${escapeHtml(game.mod.version)}</span>
          </div>
          <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
        </div>
        <h2 class="modal-title" id="modal-heading">Pilih Varian Kontrol Lokalisasi</h2>
        <p class="modal-body">
          Paket mod ini menyediakan beberapa varian aset tombol. Pilih varian yang sesuai dengan perangkat yang Anda gunakan.
        </p>
        <div class="variant-grid" role="radiogroup" aria-label="Varian mod">
          ${options}
        </div>
        <div class="modal-footer">
          <button type="button" class="btn btn--secondary" data-modal-close>Batal</button>
          <button type="button" class="btn btn--primary" data-action="start-prepare">
            ${icons.download}
            Lanjutkan Pemeriksaan
          </button>
        </div>
      </div>`;
  }

  // Step 1: Downloading / Verifying / Inspecting OR Step 2.5: Applying Install
  if (step === "preparing" || step === "installing") {
    const prog = modal.progress;
    const pct = prog?.percent ?? (step === "installing" ? 60 : 12);
    const downloaded = prog ? formatBytes(prog.bytesDownloaded) : "0 B";
    const total = prog?.totalBytes
      ? formatBytes(prog.totalBytes)
      : formatBytes(game.mod.archiveSizeBytes);
    const stageLabel =
      step === "installing"
        ? "Memasang Mod"
        : prog?.stage === "inspecting"
          ? "Memindai SHA-256"
          : prog?.stage === "cached"
            ? "Cache Terverifikasi"
            : "Mengunduh Paket";

    return `
      <div class="modal-card" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
        <div class="modal-top">
          <div class="modal-context">
            <span class="badge badge--info">${escapeHtml(stageLabel)}</span>
            <span class="modal-context__label">${escapeHtml(game.title)} · v${escapeHtml(game.mod.version)}</span>
          </div>
        </div>
        <h2 class="modal-title" id="modal-heading">
          ${step === "installing" ? "Menerapkan File Lokalisasi..." : "Mengunduh & Memeriksa Direktori Game..."}
        </h2>
        <p class="modal-body">
          ${escapeHtml(prog?.message ?? "Menyiapkan arsip mod terverifikasi SHA-256...")}
        </p>
        <div class="progress-block">
          <div class="progress-header">
            <span>Progres</span>
            <span>${pct}%</span>
          </div>
          <div class="progress-track" role="progressbar" aria-valuenow="${pct}" aria-valuemin="0" aria-valuemax="100">
            <div class="progress-fill" style="width: ${pct}%"></div>
          </div>
          <div class="progress-meta">
            <span>${escapeHtml(downloaded)} / ${escapeHtml(total)}</span>
            <span>SHA-256 Wajib</span>
          </div>
        </div>
        <div class="modal-footer">
          ${
            step === "preparing"
              ? `<button type="button" class="btn btn--secondary" data-action="cancel-download">Batal Unduhan</button>`
              : `<button type="button" class="btn btn--secondary" disabled>Menulis Transaksi Aman...</button>`
          }
        </div>
      </div>`;
  }

  // Step 2: Smart Pre-Install Inspection Report Review (5 Status Tiers)
  if (step === "review" && modal.prepared) {
    const report = modal.prepared.inspection;

    if (report.status === "safe") {
      return `
        <div class="modal-card" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
          <div class="modal-top">
            <div class="modal-context">
              <span class="badge badge--success">Siap Dipasang</span>
              <span class="modal-context__label">${escapeHtml(game.title)} · Pre-Install Scan</span>
            </div>
            <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
          </div>
          <h2 class="modal-title" id="modal-heading">Pemeriksaan Direktori Aman</h2>
          <div class="inset-box inset-box--success">
            <strong>Verifikasi SHA-256 & Konflik Lulus</strong>
            <span>${escapeHtml(report.summary || "Tidak ada konflik mod pihak ketiga. Backup selektif otomatis akan dibuat sebelum menulis file.")}</span>
          </div>
          <div class="inset-box">
            <div class="inset-box__item">${escapeHtml(modal.gameRoot)}</div>
          </div>
          <div class="modal-footer">
            <button type="button" class="btn btn--secondary" data-modal-close>Batal</button>
            <button type="button" class="btn btn--primary" data-action="execute-install" data-decision="allow_safe_only">
              Pasang Mod Sekarang
            </button>
          </div>
        </div>`;
    }

    if (report.status === "clean_upgrade") {
      return `
        <div class="modal-card" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
          <div class="modal-top">
            <div class="modal-context">
              <span class="badge badge--info">Upgrade Bersih</span>
              <span class="modal-context__label">${escapeHtml(game.title)} · Pre-Install Scan</span>
            </div>
            <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
          </div>
          <h2 class="modal-title" id="modal-heading">
            Perbarui ke v${escapeHtml(game.mod.version)}
          </h2>
          <div class="inset-box inset-box--success">
            <strong>Backup vanilla asli tetap aman tidak tertimpa</strong>
            <span>${escapeHtml(
              report.summary ||
                `Terdeteksi pemasangan sebelumnya${report.existingReceiptVersion ? ` (v${report.existingReceiptVersion})` : ""}. Pembaruan hanya mengganti berkas mod.`
            )}</span>
          </div>
          <div class="modal-footer">
            <button type="button" class="btn btn--secondary" data-modal-close>Batal</button>
            <button type="button" class="btn btn--primary" data-action="execute-install" data-decision="allow_safe_only">
              Perbarui Sekarang
            </button>
          </div>
        </div>`;
    }

    if (report.status === "warn_modified") {
      const modifiedFiles = report.files.filter(
        (f: FileInspectionDetail) =>
          f.exists && !f.matchesVanilla && !f.matchesInstalledMod && !f.matchesPreviousMod
      );
      const listToShow = modifiedFiles.length > 0 ? modifiedFiles : report.files;

      return `
        <div class="modal-card modal-card--warn" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
          <div class="modal-top">
            <div class="modal-context">
              <span class="badge badge--warn">Perlu Konfirmasi</span>
              <span class="modal-context__label">${escapeHtml(game.title)} · Pre-Install Scan</span>
            </div>
            <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
          </div>
          <h2 class="modal-title" id="modal-heading">Berkas Game Tidak Cocok Versi Original</h2>
          <p class="modal-body">
            ${escapeHtml(report.summary || "Beberapa berkas target memiliki hash SHA-256 yang berbeda dari daftar original katalog (kemungkinan mod lain atau patch game baru).")}
          </p>
          <div class="inset-box inset-box--warn">
            <ul class="inset-box__list">
              ${listToShow
                .map(
                  (f) => `
                  <li class="inset-box__item inset-box__item--warn">
                    ${escapeHtml(f.relativePath)} (SHA-256 tidak cocok)
                    ${f.note ? `<span class="inset-box__item-note">${escapeHtml(f.note)}</span>` : ""}
                  </li>`
                )
                .join("")}
            </ul>
          </div>
          <p class="modal-body">
            Jika Anda ragu, batalkan dan jalankan <strong>Verify Game Files</strong> di Steam/Epic terlebih dahulu. Jika lanjut, kondisi berkas saat ini tetap akan di-backup dulu sebelum ditimpa.
          </p>
          <label class="confirm-check">
            <input
              type="checkbox"
              id="warn-confirm-checkbox"
              ${modal.warnConfirmed ? "checked" : ""}
            />
            <span>Saya memahami berkas target sudah dimodifikasi dan ingin tetap menimpa (backup kondisi saat ini terlebih dahulu).</span>
          </label>
          <div class="modal-footer">
            <button type="button" class="btn btn--secondary" data-modal-close>Batal</button>
            <button
              type="button"
              class="btn btn--warn"
              data-action="execute-install"
              data-decision="proceed_with_warning"
              ${modal.warnConfirmed ? "" : "disabled"}
            >
              Tetap Timpa (Backup dulu)
            </button>
          </div>
        </div>`;
    }

    if (report.status === "conflict_resolvable") {
      return `
        <div class="modal-card modal-card--danger" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
          <div class="modal-top">
            <div class="modal-context">
              <span class="badge badge--danger">Konflik Terdeteksi</span>
              <span class="modal-context__label">${escapeHtml(game.title)} · Shadow Mod Scan</span>
            </div>
            <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
          </div>
          <h2 class="modal-title" id="modal-heading">Mod Pihak Ketiga Akan Menimpa Mod Ini</h2>
          <p class="modal-body">
            ${escapeHtml(report.summary || "Terdeteksi mod lokalisasi pihak ketiga yang berkonflik dengan paket resmi Milkyponi.")}
          </p>
          <div class="inset-box inset-box--danger">
            <ul class="inset-box__list">
              ${report.conflicts
                .map(
                  (c) => `
                  <li class="inset-box__item inset-box__item--danger">
                    ${escapeHtml(c.matchedPath)}
                    <span class="inset-box__item-note">${escapeHtml(c.message)}</span>
                  </li>`
                )
                .join("")}
            </ul>
          </div>
          <div class="inset-box">
            <strong>Solusi Aman — Karantina Lokal</strong>
            <span class="modal-body">
              Berkas konflik di atas akan dipindahkan dengan aman ke folder <strong>Karantina</strong> aplikasi — <strong>tidak dihapus permanen</strong> — sehingga Anda tetap dapat mengaksesnya kapan saja.
            </span>
          </div>
          <div class="modal-footer">
            <button type="button" class="btn btn--secondary" data-modal-close>Batal</button>
            <button
              type="button"
              class="btn btn--primary"
              data-action="execute-install"
              data-decision="quarantine_conflicts_and_proceed"
            >
              Karantina Konflik &amp; Pasang
            </button>
          </div>
        </div>`;
    }

    // blocked_incompatible
    return `
      <div class="modal-card modal-card--danger" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
        <div class="modal-top">
          <div class="modal-context">
            <span class="badge badge--danger">Instalasi Diblokir</span>
            <span class="modal-context__label">${escapeHtml(game.title)} · Pre-Install Scan</span>
          </div>
          <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
        </div>
        <h2 class="modal-title" id="modal-heading">Direktori Game Tidak Kompatibel</h2>
        <p class="modal-body">
          ${escapeHtml(report.summary || "Ditemukan masalah kritis yang mencegah pemasangan aman pada folder game ini.")}
        </p>
        ${
          report.conflicts.length > 0
            ? `<div class="inset-box inset-box--danger">
                <ul class="inset-box__list">
                  ${report.conflicts
                    .map(
                      (c) => `
                      <li class="inset-box__item inset-box__item--danger">
                        ${escapeHtml(c.matchedPath)}
                        <span class="inset-box__item-note">${escapeHtml(c.message)}</span>
                      </li>`
                    )
                    .join("")}
                </ul>
              </div>`
            : ""
        }
        <p class="modal-body">
          Jalankan <strong>Verify Game Files</strong> pada launcher Anda atau periksa ulang folder instalasi yang dipilih.
        </p>
        <div class="modal-footer">
          <button type="button" class="btn btn--secondary" data-modal-close>Tutup</button>
          <button type="button" class="btn btn--primary" disabled>Pasang Mod Diblokir</button>
        </div>
      </div>`;
  }

  // Step 3: Success Screen with Platform Hints + Copy button
  if (step === "success" && modal.result) {
    const { receipt, quarantinedItems, platformHints } = modal.result;
    return `
      <div class="modal-card modal-card--success" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
        <div class="modal-top">
          <div class="modal-context">
            <span class="badge badge--success">Berhasil Dipasang</span>
            <span class="modal-context__label">${escapeHtml(game.title)} · v${escapeHtml(receipt.modVersion)}</span>
          </div>
          <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
        </div>
        <h2 class="modal-title" id="modal-heading">Lokalisasi Siap Digunakan</h2>
        <div class="inset-box inset-box--success">
          <strong>${receipt.files.length} berkas berhasil diterapkan secara transaksional.</strong>
          <span>Receipt instalasi dan backup original telah dicatat dengan aman.</span>
        </div>
        ${
          quarantinedItems.length > 0
            ? `<div class="inset-box">
                <div class="detail-section-label">Berkas Dipindahkan ke Karantina (${quarantinedItems.length})</div>
                <ul class="inset-box__list">
                  ${quarantinedItems
                    .map((item) => `<li class="inset-box__item">${escapeHtml(item)}</li>`)
                    .join("")}
                </ul>
              </div>`
            : ""
        }
        ${
          platformHints.length > 0
            ? `<div class="hints-box">
                <div class="hints-box__title">Catatan Platform</div>
                ${platformHints
                  .map((hint, idx) => {
                    const copyable = extractCopyableCommand(hint);
                    return `
                      <div class="hint-line ${copyable ? "hint-line--cmd" : ""}">
                        <span>${escapeHtml(hint)}</span>
                        ${
                          copyable
                            ? `<button type="button" class="btn btn--secondary btn--sm" data-copy-text="${escapeHtml(copyable)}" data-copy-idx="${idx}">
                                ${icons.copy}
                                Salin
                              </button>`
                            : ""
                        }
                      </div>`;
                  })
                  .join("")}
              </div>`
            : ""
        }
        <div class="modal-footer">
          <button type="button" class="btn btn--primary" data-modal-close>Selesai</button>
        </div>
      </div>`;
  }

  // Error State
  return `
    <div class="modal-card modal-card--danger" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
      <div class="modal-top">
        <div class="modal-context">
          <span class="badge badge--danger">Gagal</span>
          <span class="modal-context__label">${escapeHtml(game.title)}</span>
        </div>
        <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
      </div>
      <h2 class="modal-title" id="modal-heading">Proses Instalasi Terhenti</h2>
      <div class="inset-box inset-box--danger">
        <span class="inset-box__item--danger">${escapeHtml(modal.errorText ?? "Terjadi kesalahan saat menyiapkan atau memasang mod.")}</span>
      </div>
      <div class="modal-footer">
        <button type="button" class="btn btn--secondary" data-modal-close>Tutup</button>
        <button type="button" class="btn btn--primary" data-action="start-prepare">Coba Lagi</button>
      </div>
    </div>`;
}

function renderRestoreModal(modal: RestoreModalState): string {
  const { game, step } = modal;
  const strategy = game.receipt?.strategy ?? game.catalogGame?.mod.strategy;
  const isPakPatch = strategy === "heaps_pak_patch";

  if (step === "stale_backup") {
    return `
      <div class="modal-card modal-card--warn" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
        <div class="modal-top">
          <div class="modal-context">
            <span class="badge badge--warn">Restore Guard Aktif</span>
            <span class="modal-context__label">${escapeHtml(game.title)}</span>
          </div>
          <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
        </div>
        <h2 class="modal-title" id="modal-heading">Game Telah Diperbarui Secara Eksternal</h2>
        <p class="modal-body">
          Launcher (Steam / Epic / GOG) memperbarui build game setelah mod dipasang. Mengembalikan backup versi lama dapat menimpa berkas patch game terbaru.
        </p>
        ${
          modal.staleReason
            ? `<div class="inset-box inset-box--warn">
                <span class="inset-box__item inset-box__item--warn">${escapeHtml(modal.staleReason)}</span>
              </div>`
            : ""
        }
        <div class="inset-box">
          <strong>Disarankan:</strong>
          <span class="modal-body">Gunakan fitur <strong>Verify Game Files</strong> di Steam atau Epic Games Launcher agar file game kembali bersih sesuai versi terbaru.</span>
        </div>
        <div class="modal-footer">
          <button type="button" class="btn btn--primary" data-modal-close>Batal (Disarankan)</button>
          <button type="button" class="btn btn--warn" data-action="force-restore">
            Paksa Restore (Berisiko)
          </button>
        </div>
      </div>`;
  }

  if (step === "error") {
    return `
      <div class="modal-card modal-card--danger" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
        <div class="modal-top">
          <div class="modal-context">
            <span class="badge badge--danger">Gagal Restore</span>
            <span class="modal-context__label">${escapeHtml(game.title)}</span>
          </div>
          <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
        </div>
        <h2 class="modal-title" id="modal-heading">Tidak Dapat Memulihkan Berkas</h2>
        <div class="inset-box inset-box--danger">
          <span class="inset-box__item--danger">${escapeHtml(modal.errorText ?? "Gagal memulihkan file original.")}</span>
        </div>
        <div class="modal-footer">
          <button type="button" class="btn btn--secondary" data-modal-close>Tutup</button>
        </div>
      </div>`;
  }

  return `
    <div class="modal-card" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
      <div class="modal-top">
        <div class="modal-context">
          <span class="badge badge--neutral">Restore Vanilla</span>
          <span class="modal-context__label">${escapeHtml(game.title)}</span>
        </div>
        <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
      </div>
      <h2 class="modal-title" id="modal-heading">Kembalikan Game ke Bahasa Original?</h2>
      <p class="modal-body">
        ${
          isPakPatch
            ? "Aplikasi akan menambal balik entry bahasa asli ke res.pak secara instan dengan hasil bit-exact sesuai kondisi sebelum mod dipasang."
            : "Berkas mod lokalisasi akan dicabut dan file original dari backup lokal akan dikembalikan dengan pemeriksaan Restore Guard."
        }
      </p>
      <div class="inset-box">
        <div class="inset-box__item">${escapeHtml(game.installPath)}</div>
      </div>
      <div class="modal-footer">
        <button type="button" class="btn btn--secondary" data-modal-close ${step === "restoring" ? "disabled" : ""}>Batal</button>
        <button type="button" class="btn btn--primary" data-action="confirm-restore" ${step === "restoring" ? "disabled" : ""}>
          ${icons.restore}
          ${step === "restoring" ? "Memulihkan..." : "Restore Vanilla"}
        </button>
      </div>
    </div>`;
}

function renderRequestModal(modal: RequestModalState): string {
  const stores = ["Steam", "Epic", "GOG", "Heroic", "Faugus", "Lutris", "Manual"];

  if (modal.response) {
    const status = modal.response.status;
    const isCreated = status === "created" || status === "submitted";
    const isUpvoted = status === "upvoted";
    const badgeClass = isCreated
      ? "badge--success"
      : isUpvoted
        ? "badge--accent"
        : "badge--info";
    const badgeText = isCreated
      ? "Request Baru Dibuat"
      : isUpvoted
        ? "+1 Vote Ditambahkan"
        : "Siap Dikirim via GitHub";
    const headingText = isCreated
      ? `Request Terkirim — ${modal.title}`
      : isUpvoted
        ? `Suara (+1 Vote) Tercatat — ${modal.title}`
        : `Request Lokalisasi — ${modal.title}`;
    const boxClass = isCreated || isUpvoted ? "inset-box inset-box--success" : "inset-box";

    return `
      <div class="modal-card modal-card--success" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
        <div class="modal-top">
          <div class="modal-context">
            <span class="badge ${badgeClass}">
              ${badgeText}
            </span>
          </div>
          <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
        </div>
        <h2 class="modal-title" id="modal-heading">${escapeHtml(headingText)}</h2>
        <div class="${boxClass}">
          <strong>${
            isCreated
              ? "Issue antrean lokalisasi baru telah dibuat."
              : isUpvoted
                ? "Game ini sudah ada di antrean — dukungan Anda telah dihitung (+1)."
                : "Lanjutkan pengiriman melalui halaman GitHub Issue."
          }</strong>
          <span>${escapeHtml(modal.response.message)}</span>
        </div>
        <div class="modal-footer">
          <button type="button" class="btn btn--secondary" data-modal-close>Tutup</button>
          ${
            modal.response.issueUrl
              ? `<button type="button" class="btn btn--primary" data-open-url="${escapeHtml(modal.response.issueUrl)}">
                  ${icons.external}
                  Buka Issue di GitHub
                </button>`
              : ""
          }
        </div>
      </div>`;
  }

  return `
    <div class="modal-card" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
      <div class="modal-top">
        <div class="modal-context">
          <span class="badge badge--accent">Request Game</span>
          <span class="modal-context__label">Antrean Lokalisasi Milkyponi</span>
        </div>
        <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
      </div>
      <h2 class="modal-title" id="modal-heading">Ajukan Request Lokalisasi Game</h2>
      <p class="modal-body">
        Kirim judul game yang belum tersedia di katalog resmi agar masuk ke antrean penilaian tim lokalisasi Milky Brain.
      </p>
      <form id="request-game-form" class="form-stack">
        <div class="form-field">
          <label class="form-label" for="req-title">Judul Game</label>
          <input
            id="req-title"
            class="input"
            type="text"
            maxlength="120"
            required
            placeholder="Contoh: Hollow Knight: Silksong"
            value="${escapeHtml(modal.title)}"
          />
        </div>
        <div class="form-field">
          <label class="form-label" for="req-store">Platform Store / Launcher</label>
          <select id="req-store" class="select">
            ${stores
              .map(
                (s) =>
                  `<option value="${s}" ${modal.storeName === s ? "selected" : ""}>${s}</option>`
              )
              .join("")}
          </select>
        </div>
        <div class="form-field">
          <label class="form-label" for="req-store-id">Steam AppID / Store ID (Opsional)</label>
          <input
            id="req-store-id"
            class="input mono"
            type="text"
            placeholder="Contoh: 1030300"
            value="${escapeHtml(modal.storeId)}"
          />
        </div>
        <div class="form-field">
          <label class="form-label" for="req-note">Catatan Tambahan (Opsional)</label>
          <textarea
            id="req-note"
            class="textarea"
            maxlength="500"
            placeholder="Tulis versi game, DLC, atau catatan singkat..."
          >${escapeHtml(modal.note)}</textarea>
        </div>
        ${
          modal.errorText
            ? `<div class="inset-box inset-box--danger">
                <span class="inset-box__item--danger">${escapeHtml(modal.errorText)}</span>
              </div>`
            : ""
        }
        <div class="modal-footer">
          <button type="button" class="btn btn--secondary" data-modal-close ${modal.submitting ? "disabled" : ""}>Batal</button>
          <button type="submit" class="btn btn--primary" ${modal.submitting ? "disabled" : ""}>
            ${icons.request}
            ${modal.submitting ? "Mengirim..." : "Kirim Request"}
          </button>
        </div>
      </form>
    </div>`;
}

function renderManualFolderModal(modal: ManualFolderModalState): string {
  return `
    <div class="modal-card" role="dialog" aria-modal="true" aria-labelledby="modal-heading">
      <div class="modal-top">
        <div class="modal-context">
          <span class="badge badge--info">Folder Manual</span>
          ${
            modal.targetCatalogGame
              ? `<span class="modal-context__label">${escapeHtml(modal.targetCatalogGame.title)}</span>`
              : ""
          }
        </div>
        <button type="button" class="btn--icon" data-modal-close aria-label="Tutup dialog">${icons.close}</button>
      </div>
      <h2 class="modal-title" id="modal-heading">Tambah Path Folder Game</h2>
      <p class="modal-body">
        Pada aplikasi desktop Tauri, tombol ini membuka pemilih folder native OS. Di mode pratinjau browser, masukkan path folder instalasi secara langsung.
      </p>
      <form id="manual-folder-form" class="form-stack">
        <div class="form-field">
          <label class="form-label" for="manual-folder-input">Path Direktori Game</label>
          <input
            id="manual-folder-input"
            class="input mono"
            type="text"
            required
            placeholder="/mnt/Games/SteamLibrary/steamapps/common/NamaGame"
            value="${escapeHtml(modal.pathInput)}"
          />
        </div>
        ${
          modal.errorText
            ? `<div class="inset-box inset-box--danger">
                <span class="inset-box__item--danger">${escapeHtml(modal.errorText)}</span>
              </div>`
            : ""
        }
        <div class="modal-footer">
          <button type="button" class="btn btn--secondary" data-modal-close ${modal.submitting ? "disabled" : ""}>Batal</button>
          <button type="submit" class="btn btn--primary" ${modal.submitting ? "disabled" : ""}>
            ${icons.folderPlus}
            ${modal.submitting ? "Memeriksa..." : "Tambahkan Folder"}
          </button>
        </div>
      </form>
    </div>`;
}

export function renderModal(container: HTMLElement): void {
  const modal = state.modal;
  if (!modal) {
    container.innerHTML = "";
    return;
  }

  let bodyHtml = "";
  switch (modal.type) {
    case "install":
      bodyHtml = renderInstallModal(modal);
      break;
    case "restore":
      bodyHtml = renderRestoreModal(modal);
      break;
    case "request":
      bodyHtml = renderRequestModal(modal);
      break;
    case "manual_folder":
      bodyHtml = renderManualFolderModal(modal);
      break;
  }

  container.innerHTML = `<div class="modal-backdrop" data-backdrop="true">${bodyHtml}</div>`;

  // Backdrop click closes modal
  const backdrop = container.querySelector<HTMLElement>("[data-backdrop='true']");
  backdrop?.addEventListener("click", (evt) => {
    if (evt.target === backdrop) {
      closeModal();
    }
  });

  // Close buttons
  container.querySelectorAll<HTMLButtonElement>("[data-modal-close]").forEach((btn) => {
    btn.addEventListener("click", () => closeModal());
  });

  // Install modal actions
  container.querySelectorAll<HTMLInputElement>("input[name='mod-variant']").forEach((radio) => {
    radio.addEventListener("change", () => {
      if (radio.checked) {
        setSelectedInstallVariant(radio.value);
      }
    });
  });

  const warnCheckbox = container.querySelector<HTMLInputElement>("#warn-confirm-checkbox");
  warnCheckbox?.addEventListener("change", () => {
    setInstallWarnConfirmed(warnCheckbox.checked);
  });

  container.querySelector<HTMLButtonElement>("[data-action='start-prepare']")?.addEventListener("click", () => {
    void startPrepareInstall();
  });

  container.querySelector<HTMLButtonElement>("[data-action='cancel-download']")?.addEventListener("click", () => {
    void cancelActiveInstallDownload();
  });

  container.querySelectorAll<HTMLButtonElement>("[data-action='execute-install']").forEach((btn) => {
    btn.addEventListener("click", () => {
      const decision = btn.dataset.decision as
        | "allow_safe_only"
        | "proceed_with_warning"
        | "quarantine_conflicts_and_proceed"
        | undefined;
      if (decision) {
        void confirmExecuteInstall(decision);
      }
    });
  });

  // Copy hint buttons
  container.querySelectorAll<HTMLButtonElement>("[data-copy-text]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const text = btn.dataset.copyText ?? "";
      const ok = await copyToClipboard(text);
      if (ok) {
        pushToast("success", "Disalin ke Clipboard", text, 2800);
      }
    });
  });

  // Restore modal actions
  container.querySelector<HTMLButtonElement>("[data-action='confirm-restore']")?.addEventListener("click", () => {
    void confirmRestoreVanilla(false);
  });
  container.querySelector<HTMLButtonElement>("[data-action='force-restore']")?.addEventListener("click", () => {
    void confirmRestoreVanilla(true);
  });

  // External link buttons (GitHub issue fallback)
  container.querySelectorAll<HTMLButtonElement>("[data-open-url]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const url = btn.dataset.openUrl;
      if (url) {
        void openExternalUrlAction(url);
      }
    });
  });

  // Request game form
  const reqForm = container.querySelector<HTMLFormElement>("#request-game-form");
  if (reqForm) {
    const titleInput = reqForm.querySelector<HTMLInputElement>("#req-title");
    const storeSelect = reqForm.querySelector<HTMLSelectElement>("#req-store");
    const storeIdInput = reqForm.querySelector<HTMLInputElement>("#req-store-id");
    const noteInput = reqForm.querySelector<HTMLTextAreaElement>("#req-note");

    titleInput?.addEventListener("input", () => updateRequestForm({ title: titleInput.value }));
    storeSelect?.addEventListener("change", () => updateRequestForm({ storeName: storeSelect.value }));
    storeIdInput?.addEventListener("input", () => updateRequestForm({ storeId: storeIdInput.value }));
    noteInput?.addEventListener("input", () => updateRequestForm({ note: noteInput.value }));

    reqForm.addEventListener("submit", (evt) => {
      evt.preventDefault();
      void submitGameRequestForm();
    });
  }

  // Manual folder form
  const manualForm = container.querySelector<HTMLFormElement>("#manual-folder-form");
  if (manualForm && modal.type === "manual_folder") {
    const input = manualForm.querySelector<HTMLInputElement>("#manual-folder-input");
    manualForm.addEventListener("submit", (evt) => {
      evt.preventDefault();
      void submitManualFolderPath(input?.value ?? "", modal.targetCatalogGame);
    });
  }

  // Move focus cleanly into dialog if focus is not already inside it
  const dialog = container.querySelector<HTMLElement>("[role='dialog']");
  if (dialog && !dialog.contains(document.activeElement)) {
    const focusable = dialog.querySelector<HTMLElement>(
      "input:not([disabled]):not([type='radio']), select:not([disabled]), textarea:not([disabled]), button:not([disabled])"
    );
    focusable?.focus();
  }
}
