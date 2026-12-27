<script lang="ts">
  import { onMount, type Snippet } from "svelte";
  import "$lib/styles/design-system.css";
  import { projectStore } from "$lib/stores/projectStore.svelte";
  import { setHeaderSlotContext } from "$lib/utils/headerSlot";
  import ProjectHub from "$lib/components/ProjectHub.svelte";
  import MatchTaggingWorkspace from "$lib/components/MatchTaggingWorkspace.svelte";
  import TelestrationStudio from "$lib/components/TelestrationStudio.svelte";
  import PlaylistExportHub from "$lib/components/PlaylistExportHub.svelte";
  import {
    FolderOpen,
    Scissors,
    Sparkles,
    Film,
    LayoutGrid,
    Save,
    Flame,
    MessageCircle,
    MonitorPlay,
    Shield,
    BarChart3,
    FilePlus,
    ChevronDown,
    Check,
    Link2,
    Pencil,
    XCircle,
    AlertTriangle,
    Clock,
    RefreshCw,
    FolderSymlink,
    Sun,
    Moon,
    Contrast,
    Crown,
    Info,
    ExternalLink,
    Heart,
  } from "lucide-svelte";
  import pkg from "../../package.json";
  import {
    checkForAppUpdate,
    installUpdateAndRelaunch,
    type Update,
  } from "$lib/utils/updater";

  type AppTheme = "dark" | "soft" | "light" | "royal";
  const THEME_STORAGE_KEY = "futsaltag_theme_v1";
  const THEME_LABELS: Record<AppTheme, string> = {
    dark: "Gelap",
    soft: "Lembut",
    light: "Terang",
    royal: "Biru Emas",
  };

  function readSavedTheme(): AppTheme {
    if (typeof localStorage === "undefined") return "dark";
    try {
      const saved = localStorage.getItem(THEME_STORAGE_KEY);
      if (saved === "light" || saved === "soft" || saved === "dark" || saved === "royal") {
        return saved;
      }
    } catch {}
    return "dark";
  }

  let appTheme = $state<AppTheme>(readSavedTheme());

  $effect(() => {
    if (typeof document !== "undefined") {
      if (appTheme === "dark") {
        delete document.documentElement.dataset.theme;
      } else {
        document.documentElement.dataset.theme = appTheme;
      }
    }
    if (typeof localStorage !== "undefined") {
      try {
        localStorage.setItem(THEME_STORAGE_KEY, appTheme);
      } catch {}
    }
  });

  function cycleAppTheme() {
    appTheme =
      appTheme === "dark"
        ? "soft"
        : appTheme === "soft"
          ? "light"
          : appTheme === "light"
            ? "royal"
            : "dark";
  }

  let isHeatmapOpen = $state(false);
  let isWhatsAppOpen = $state(false);
  let isPresentationOpen = $state(false);
  let isTeamDbOpen = $state(false);
  let isSeasonAnalyticsOpen = $state(false);
  let isShiftTimesOpen = $state(false);
  let isProjectMenuOpen = $state(false);
  let isProMenuOpen = $state(false);
  let isStageMenuOpen = $state(false);
  let headerSnippet = $state<Snippet | null>(null);

  setHeaderSlotContext({
    set: (s) => {
      headerSnippet = s;
    },
    clear: (s) => {
      if (headerSnippet === s) headerSnippet = null;
    },
  });

  const STAGE_OPTIONS = [
    { id: "hub", label: "Hub", title: "Hub Proyek", icon: FolderOpen },
    { id: "tagging", label: "Tagging", title: "Tagging & Klip Pertandingan", icon: Scissors },
    { id: "telestrator", label: "Telestrasi", title: "Studio Telestrasi & AI Tracking", icon: Sparkles },
    { id: "playlist_export", label: "Presentasi", title: "Presentasi, Susun Klip & Ekspor Video", icon: Film },
    { id: "coachboard", label: "Taktik 2D", title: "Papan Taktik 2D FIFA Futsal (40m x 20m)", icon: LayoutGrid },
  ] as const;

  const activeStageOption = $derived(
    STAGE_OPTIONS.find((s) => s.id === projectStore.stage) ?? STAGE_OPTIONS[0],
  );
  let isEditMetaOpen = $state(false);
  let metaTitle = $state("");
  let metaKind = $state<"match" | "training">("match");
  let metaComp = $state("");
  let metaDate = $state("");
  let saveToast = $state<string | null>(null);
  let saveToastTone = $state<"ok" | "err">("ok");
  let openProjectInputEl: HTMLInputElement | undefined = $state();
  let availableUpdate = $state<Update | null>(null);
  let isCheckingUpdate = $state(false);
  let isInstallingUpdate = $state(false);
  let updateProgress = $state(0);
  let updateError = $state<string | null>(null);
  let appVersion = $state<string>(pkg.version || "0.4.2");
  let isAboutOpen = $state(false);
  let isDonateOpen = $state(false);
  let donateModalReason = $state<"startup" | "export" | "manual">("manual");
  let hideStartupDonate30d = $state(false);
  const STARTUP_DONATE_SNOOZE_KEY = "futsaltag_hide_startup_donate_until_v1";
  const STARTUP_DONATE_SNOOZE_MS = 30 * 24 * 60 * 60 * 1000;
  const isProjectorWindow =
    typeof window !== "undefined" &&
    new URLSearchParams(window.location.search).get("screen") === "presenter";
  let showSplash = $state(!isProjectorWindow);
  let isSplashLeaving = $state(false);
  let splashHoldTimer: ReturnType<typeof setTimeout> | null = null;
  let splashFadeTimer: ReturnType<typeof setTimeout> | null = null;
  let lastHandledDonateNonce = 0;

  function isStartupDonateSnoozed(): boolean {
    if (typeof localStorage === "undefined") return false;
    try {
      const raw = localStorage.getItem(STARTUP_DONATE_SNOOZE_KEY);
      return Number(raw || "0") > Date.now();
    } catch {
      return false;
    }
  }

  function openDonateModal(reason: "startup" | "export" | "manual" = "manual") {
    donateModalReason = reason;
    hideStartupDonate30d = false;
    isDonateOpen = true;
  }

  function closeDonateModal() {
    if (donateModalReason === "startup" && hideStartupDonate30d) {
      try {
        if (typeof localStorage !== "undefined") {
          localStorage.setItem(
            STARTUP_DONATE_SNOOZE_KEY,
            String(Date.now() + STARTUP_DONATE_SNOOZE_MS),
          );
        }
      } catch {}
    }
    hideStartupDonate30d = false;
    isDonateOpen = false;
  }

  function dismissSplash(openStartupDonate: boolean = true) {
    if (splashHoldTimer) {
      clearTimeout(splashHoldTimer);
      splashHoldTimer = null;
    }
    if (splashFadeTimer) {
      clearTimeout(splashFadeTimer);
      splashFadeTimer = null;
    }
    if (!showSplash) return;
    showSplash = false;
    isSplashLeaving = false;
    if (openStartupDonate && !isProjectorWindow && !isStartupDonateSnoozed()) {
      openDonateModal("startup");
    }
  }

  $effect(() => {
    const nonce = projectStore.donatePromptNonce;
    if (!isProjectorWindow && nonce > lastHandledDonateNonce) {
      lastHandledDonateNonce = nonce;
      if (!showSplash) {
        openDonateModal(projectStore.donatePromptReason);
      }
    }
  });

  async function openArfLabs() {
    const url = "https://arflabs.web.id";
    try {
      if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
        const { openUrl } = await import("@tauri-apps/plugin-opener");
        await openUrl(url);
        return;
      }
    } catch {}
    if (typeof window !== "undefined") {
      window.open(url, "_blank", "noopener,noreferrer");
    }
  }

  function showSaveToast(msg: string, tone: "ok" | "err" = "ok") {
    saveToastTone = tone;
    saveToast = msg;
    setTimeout(() => {
      if (saveToast === msg) saveToast = null;
    }, tone === "err" ? 3600 : 2800);
  }

  async function handleManualCheckUpdate() {
    isProjectMenuOpen = false;
    if (isCheckingUpdate || isInstallingUpdate) return;
    isCheckingUpdate = true;
    updateError = null;
    try {
      const update = await checkForAppUpdate();
      if (update) {
        availableUpdate = update;
      } else {
        showSaveToast("ARF FutsalTag sudah versi terbaru");
      }
    } catch (err: any) {
      const raw = String(err?.message || err || "");
      const isNotPublished = /404|not found|release|json|status/i.test(raw);
      showSaveToast(
        isNotPublished
          ? "Rilis update publik belum tersedia (repo masih Private / belum ada latest.json)"
          : "Gagal memeriksa update (periksa koneksi internet)",
        "err",
      );
    } finally {
      isCheckingUpdate = false;
    }
  }

  async function handleInstallUpdate() {
    if (!availableUpdate || isInstallingUpdate) return;
    projectStore.flushPendingEdits();
    if (
      projectStore.hasUnsavedChanges &&
      !confirm("Ada perubahan proyek yang belum disimpan. Tetap lanjutkan update & restart?")
    ) {
      return;
    }
    isInstallingUpdate = true;
    updateProgress = 0;
    updateError = null;
    try {
      await installUpdateAndRelaunch(availableUpdate, (pct) => {
        updateProgress = pct;
      });
    } catch (err: any) {
      updateError = err?.message || "Gagal mengunduh update.";
      isInstallingUpdate = false;
    }
  }

  onMount(() => {
    if (isProjectorWindow) return;
    if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
      import("@tauri-apps/api/app")
        .then(({ getVersion }) => getVersion())
        .then((v) => {
          if (v) appVersion = v;
        })
        .catch(() => {});
    }
    projectStore.checkAutoSaveRecovery();
    const updateTimer = setTimeout(() => {
      checkForAppUpdate()
        .then((u) => {
          if (u) availableUpdate = u;
        })
        .catch(() => {});
    }, 3000);
    const timer = setInterval(() => {
      projectStore.runAutoSave();
    }, 60_000);

    const onWindowKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        handleSaveProject(e.shiftKey);
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "n") {
        const tag = (e.target as HTMLElement)?.tagName;
        if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
        e.preventDefault();
        handleNewProject();
      } else if (e.key === "Escape") {
        if (showSplash) {
          dismissSplash(true);
          return;
        }
        if (isAboutOpen) isAboutOpen = false;
        if (isDonateOpen) closeDonateModal();
        if (isEditMetaOpen) isEditMetaOpen = false;
      }
    };
    const onWindowClick = () => {
      if (isProjectMenuOpen) isProjectMenuOpen = false;
      if (isProMenuOpen) isProMenuOpen = false;
      if (isStageMenuOpen) isStageMenuOpen = false;
    };

    const onBeforeUnload = (e: BeforeUnloadEvent) => {
      projectStore.flushPendingEdits();
      const hasWork = projectStore.tags.length > 0 || Boolean(projectStore.videoSrc);
      if (projectStore.hasUnsavedChanges && hasWork) {
        e.preventDefault();
        e.returnValue = "";
      }
    };
    let disposed = false;
    let unlistenClose: (() => void) | null = null;
    let unlistenExit: (() => void) | null = null;
    let isHandlingClose = false;
    if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
      const confirmProceedToClose = async (): Promise<boolean> => {
        if (isHandlingClose) return false;
        projectStore.flushPendingEdits();
        const hasWork = projectStore.tags.length > 0 || Boolean(projectStore.videoSrc);
        if (!projectStore.hasUnsavedChanges || !hasWork) return true;

        isHandlingClose = true;
        try {
          const { confirm: tauriConfirm } = await import("@tauri-apps/plugin-dialog");
          return await tauriConfirm(
            `Proyek "${projectStore.videoTitle}" memiliki perubahan yang belum disimpan.\n\nTutup aplikasi tanpa menyimpan?`,
            {
              title: "Perubahan Belum Disimpan",
              kind: "warning",
              okLabel: "Tutup Tanpa Simpan",
              cancelLabel: "Batal",
            },
          );
        } catch {
          return true; // Never trap user if dialog fails
        } finally {
          isHandlingClose = false;
        }
      };

      import("@tauri-apps/api/window")
        .then(async ({ getCurrentWindow }) => {
          const unlisten = await getCurrentWindow().onCloseRequested(async (event) => {
            if (!(await confirmProceedToClose())) {
              event.preventDefault();
            }
          });
          if (disposed) {
            unlisten();
          } else {
            unlistenClose = unlisten;
          }
        })
        .catch(() => {});

      import("@tauri-apps/api/event")
        .then(async ({ listen }) => {
          const unlisten = await listen("futsaltag://app-exit-requested", async () => {
            if (await confirmProceedToClose()) {
              const { invoke } = await import("@tauri-apps/api/core");
              await invoke("confirm_app_exit").catch(() => {});
            }
          });
          if (disposed) {
            unlisten();
          } else {
            unlistenExit = unlisten;
          }
        })
        .catch(() => {});
    }

    if (!isProjectorWindow && showSplash) {
      splashHoldTimer = setTimeout(() => {
        isSplashLeaving = true;
        splashFadeTimer = setTimeout(() => dismissSplash(true), 260);
      }, 1350);
    }

    window.addEventListener("beforeunload", onBeforeUnload);
    window.addEventListener("keydown", onWindowKeyDown);
    window.addEventListener("click", onWindowClick);
    return () => {
      disposed = true;
      unlistenClose?.();
      unlistenExit?.();
      if (splashHoldTimer) clearTimeout(splashHoldTimer);
      if (splashFadeTimer) clearTimeout(splashFadeTimer);
      clearTimeout(updateTimer);
      clearInterval(timer);
      window.removeEventListener("beforeunload", onBeforeUnload);
      window.removeEventListener("keydown", onWindowKeyDown);
      window.removeEventListener("click", onWindowClick);
    };
  });

  async function handleSaveProject(forceSaveAs = false) {
    isProjectMenuOpen = false;
    try {
      const savedPath = await projectStore.saveProjectToDisk(forceSaveAs);
      if (savedPath) {
        const fname = savedPath.split(/[\\/]/).pop() || savedPath;
        showSaveToast(`Tersimpan: ${fname}`);
      }
    } catch (err: any) {
      alert(`Gagal menyimpan proyek: ${err?.message || err}`);
    }
  }

  async function handleOpenProjectClick() {
    isProjectMenuOpen = false;
    if (!projectStore.confirmDiscardIfDirty("membuka proyek lain")) return;
    if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
      try {
        const ok = await projectStore.openProjectFromDisk();
        if (ok) {
          showSaveToast(`Dimuat: ${projectStore.videoTitle}`);
        }
      } catch (err: any) {
        alert(`Gagal membuka proyek: ${err?.message || err}`);
      }
    } else {
      openProjectInputEl?.click();
    }
  }

  async function handleOpenRecent(filePath: string) {
    isProjectMenuOpen = false;
    if (!projectStore.confirmDiscardIfDirty("pindah ke proyek ini")) return;
    try {
      const ok = await projectStore.openProjectFromPath(filePath);
      if (ok) {
        showSaveToast(`Pindah ke: ${projectStore.videoTitle}`);
      } else {
        alert("Format berkas proyek tidak valid.");
      }
    } catch (err: any) {
      alert(`Gagal membuka riwayat proyek: ${err?.message || err}`);
    }
  }

  function handleNewProject() {
    isProjectMenuOpen = false;
    if (!projectStore.confirmDiscardIfDirty("membuat analisis baru")) return;
    projectStore.resetProject();
  }

  function handleCloseProject() {
    isProjectMenuOpen = false;
    if (!projectStore.confirmDiscardIfDirty("menutup proyek aktif")) return;
    projectStore.resetProject();
  }

  function openEditMetaModal() {
    isProjectMenuOpen = false;
    metaTitle = projectStore.videoTitle;
    metaKind = projectStore.matchKind;
    metaComp = projectStore.competitionName;
    metaDate = projectStore.matchDate;
    isEditMetaOpen = true;
  }

  function openShiftTimesModal() {
    isProjectMenuOpen = false;
    isShiftTimesOpen = true;
  }

  function saveEditMeta() {
    projectStore.updateMatchMeta({
      title: metaTitle,
      matchKind: metaKind,
      competition: metaComp,
      matchDate: metaDate,
    });
    isEditMetaOpen = false;
    showSaveToast("Info pertandingan diperbarui");
  }

  async function handleRelinkVideo() {
    isProjectMenuOpen = false;
    try {
      const ok = await projectStore.relinkVideoFile();
      if (ok) showSaveToast("Video berhasil ditautkan ulang");
    } catch (err: any) {
      alert(`Gagal menautkan video: ${err?.message || err}`);
    }
  }

  async function handleRelinkFolderMassal() {
    isProjectMenuOpen = false;
    try {
      const res = await projectStore.relinkFolderMassal();
      if (!res) return;
      const parts: string[] = [];
      if (res.mainRelinked) parts.push("Video utama");
      if (res.anglesRelinked > 0) parts.push(`${res.anglesRelinked} sudut kamera`);
      if (res.otherProjectsRelinked > 0) parts.push(`${res.otherProjectsRelinked} proyek lain di pustaka`);
      if (parts.length > 0) {
        showSaveToast(`Berhasil relink massal: ${parts.join(", ")}`);
      } else if (res.noTargets) {
        showSaveToast("Belum ada video referensi untuk dicocokkan; gunakan Relink Video untuk memilih file");
      } else {
        showSaveToast("Tidak ditemukan file video yang cocok di folder tersebut");
      }
    } catch (err: any) {
      alert(`Gagal relink folder: ${err?.message || err}`);
    }
  }

  function handleOpenProjectFile(event: Event) {
    const input = event.target as HTMLInputElement;
    if (input.files && input.files.length > 0) {
      const file = input.files[0];
      const reader = new FileReader();
      reader.onload = (e) => {
        const text = e.target?.result as string;
        if (text) {
          const ok = projectStore.importProjectJson(text);
          if (ok) {
            alert(`Berkas proyek "${file.name}" berhasil dimuat!`);
          } else {
            alert("Format berkas proyek tidak valid.");
          }
        }
      };
      reader.readAsText(file);
    }
  }
</script>

<svelte:head>
  <title>ARF FutsalTag - Futsal Video Analyser, Telestrator & Coach Board</title
  >
</svelte:head>

{#if isProjectorWindow}
  {#await import("$lib/components/SecondScreenStage.svelte") then { default: SecondScreenStage }}
    <SecondScreenStage />
  {/await}
{:else}
<div class="app-container">
  <!-- UNIFIED PRIMARY APP HEADER BAR (44px) -->
  <header class="app-header">
    <button
      type="button"
      class="brand"
      onclick={() => {
        isStageMenuOpen = false;
        projectStore.setStage("hub");
      }}
      title="ARF FutsalTag — Kembali ke Hub Proyek"
    >
      <img src="/logo.png" alt="ARF FutsalTag" class="brand-logo" />
    </button>

    <!-- STAGE SWITCHER DROPDOWN (OPSI A) -->
    <button
      type="button"
      class="stage-trigger"
      class:coach-active={projectStore.stage === "coachboard"}
      onclick={(e) => {
        e.stopPropagation();
        isProMenuOpen = false;
        isProjectMenuOpen = false;
        isStageMenuOpen = !isStageMenuOpen;
      }}
      title="Pindah Menu Utama ({activeStageOption.title})"
      aria-haspopup="menu"
      aria-expanded={isStageMenuOpen}
    >
      <activeStageOption.icon size={13} />
      <span class="stage-trigger-label">{activeStageOption.label}</span>
      {#if projectStore.stage === "tagging" && projectStore.tags.length > 0}
        <span class="tab-counter-badge">{projectStore.tags.length}</span>
      {/if}
      <ChevronDown size={11} />
    </button>

    <!-- MIDDLE WORKSPACE CONTROL SLOT -->
    <div class="header-workspace-slot">
      {#if headerSnippet}
        <span class="header-slot-sep" aria-hidden="true"></span>
        {@render headerSnippet()}
      {/if}
    </div>

    <!-- RIGHT TOOLBAR GROUP -->
    <div class="header-right-group">
      <div class="header-badges">
        <button
          type="button"
          class="btn-header-io btn-theme-toggle"
          title="Ganti Tema: Gelap → Lembut → Terang → Biru Emas (Saat ini: {THEME_LABELS[appTheme]})"
          aria-label="Ganti Tema (Saat ini: {THEME_LABELS[appTheme]})"
          onclick={cycleAppTheme}
        >
          {#if appTheme === "light"}
            <Sun size={13} />
          {:else if appTheme === "soft"}
            <Contrast size={13} />
          {:else if appTheme === "royal"}
            <Crown size={13} />
          {:else}
            <Moon size={13} />
          {/if}
        </button>
        <button
          type="button"
          class="btn-header-io btn-pro-menu"
          title="Menu Alat Pro (Klub, Musim, Presentasi, Heatmap, Paket WA)"
          onclick={(e) => {
            e.stopPropagation();
            isStageMenuOpen = false;
            isProjectMenuOpen = false;
            isProMenuOpen = !isProMenuOpen;
          }}
        >
          <Sparkles size={12} />
          <span>Alat Pro</span>
          <ChevronDown size={11} />
        </button>
        <button
          type="button"
          class="btn-header-io"
          title="Menu Manajemen Proyek (Proyek Baru, Simpan Cepat, Terakhir Dibuka, Relink)"
          onclick={(e) => {
            e.stopPropagation();
            isStageMenuOpen = false;
            isProMenuOpen = false;
            isProjectMenuOpen = !isProjectMenuOpen;
          }}
        >
          <FolderOpen size={12} />
          <span>Proyek</span>
          {#if projectStore.hasUnsavedChanges}
            <span class="dirty-dot" title="Ada perubahan belum disimpan"></span>
          {/if}
          <ChevronDown size={11} />
        </button>
        <input
          bind:this={openProjectInputEl}
          type="file"
          accept=".futsal,.json"
          onchange={handleOpenProjectFile}
          style="display: none;"
        />
        <button
          type="button"
          class="btn-header-io btn-io-save"
          onclick={() => handleSaveProject(false)}
          title={(projectStore.currentProjectFilePath
            ? `Simpan Cepat ke ${projectStore.currentProjectFilePath} (Ctrl+S)`
            : "Simpan Proyek (.futsal) (Ctrl+S)") +
            (projectStore.lastAutoSaveAt ? ` · Auto-save ${projectStore.lastAutoSaveAt}` : "")}
        >
          <Save size={12} />
          <span>{projectStore.hasUnsavedChanges ? "Simpan*" : "Simpan"}</span>
        </button>
      </div>
    </div>
  </header>

  {#if isStageMenuOpen}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <div
      class="project-dropdown stage-dropdown"
      role="menu"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
    >
      <div class="pd-sec-label">MENU UTAMA</div>
      {#each STAGE_OPTIONS as opt (opt.id)}
        {#if opt.id === "coachboard"}
          <div class="pd-divider"></div>
        {/if}
        <button
          type="button"
          class="pd-item stage-item"
          class:active={projectStore.stage === opt.id}
          title={opt.title}
          onclick={() => {
            isStageMenuOpen = false;
            projectStore.setStage(opt.id);
          }}
        >
          <opt.icon size={13} />
          <span>{opt.label}</span>
          {#if opt.id === "tagging" && projectStore.tags.length > 0}
            <span class="tab-counter-badge">{projectStore.tags.length}</span>
          {/if}
          {#if projectStore.stage === opt.id}
            <Check size={12} />
          {/if}
        </button>
      {/each}
    </div>
  {/if}

  {#if isProMenuOpen}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <div
      class="project-dropdown pro-dropdown"
      role="menu"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
    >
      <div class="pd-sec-label">ALAT ANALISIS PRO</div>
      <button
        type="button"
        class="pd-item pro-tool-item"
        onclick={() => {
          isProMenuOpen = false;
          isTeamDbOpen = true;
        }}
      >
        <Shield size={14} class="pt-sky" />
        <div class="pro-item-text">
          <div class="pro-item-title">Database Klub</div>
          <div class="pro-item-sub">Jersey &amp; roster persisten</div>
        </div>
      </button>
      <button
        type="button"
        class="pd-item pro-tool-item"
        onclick={() => {
          isProMenuOpen = false;
          isSeasonAnalyticsOpen = true;
        }}
      >
        <BarChart3 size={14} class="pt-amber" />
        <div class="pro-item-text">
          <div class="pro-item-title">Analitik Musim</div>
          <div class="pro-item-sub">Statistik lintas pertandingan</div>
        </div>
      </button>
      <button
        type="button"
        class="pd-item pro-tool-item"
        onclick={() => {
          isProMenuOpen = false;
          isPresentationOpen = true;
        }}
      >
        <MonitorPlay size={14} class="pt-purple" />
        <div class="pro-item-text">
          <div class="pro-item-title">Presenter Layar Penuh</div>
          <div class="pro-item-sub">Mode briefing TV &amp; proyektor</div>
        </div>
      </button>
      <button
        type="button"
        class="pd-item pro-tool-item"
        onclick={() => {
          isProMenuOpen = false;
          isHeatmapOpen = true;
        }}
      >
        <Flame size={14} class="pt-orange" />
        <div class="pro-item-text">
          <div class="pro-item-title">Heatmap &amp; Operan</div>
          <div class="pro-item-sub">Peta panas &amp; jaringan 5v5</div>
        </div>
      </button>
      <button
        type="button"
        class="pd-item pro-tool-item"
        onclick={() => {
          isProMenuOpen = false;
          isWhatsAppOpen = true;
        }}
      >
        <MessageCircle size={14} class="pt-emerald" />
        <div class="pro-item-text">
          <div class="pro-item-title">Ekspor Paket WA</div>
          <div class="pro-item-sub">Klip evaluasi ringan (&lt;15MB)</div>
        </div>
      </button>
    </div>
  {/if}

  {#if isProjectMenuOpen}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <div
      class="project-dropdown"
      role="menu"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
    >
      <button type="button" class="pd-item" onclick={handleNewProject}>
        <FilePlus size={13} />
        <span>Proyek Baru</span>
        <kbd>Ctrl+N</kbd>
      </button>
      <button type="button" class="pd-item" onclick={handleOpenProjectClick}>
        <FolderOpen size={13} />
        <span>Buka Berkas Proyek...</span>
      </button>
      <button type="button" class="pd-item" onclick={() => handleSaveProject(false)}>
        <Save size={13} />
        <span>{projectStore.currentProjectFilePath ? "Simpan Cepat" : "Simpan Proyek..."}</span>
        <kbd>Ctrl+S</kbd>
      </button>
      <button type="button" class="pd-item" onclick={() => handleSaveProject(true)}>
        <Save size={13} />
        <span>Simpan Sebagai File Baru...</span>
        <kbd>Ctrl+Shift+S</kbd>
      </button>
      <div class="pd-divider"></div>
      <button type="button" class="pd-item" onclick={openEditMetaModal}>
        <Pencil size={13} />
        <span>Edit Info Pertandingan</span>
      </button>
      <button type="button" class="pd-item" onclick={handleRelinkVideo}>
        <Link2 size={13} />
        <span>Tautkan Ulang Video (Relink)</span>
      </button>
      <button type="button" class="pd-item" onclick={handleRelinkFolderMassal} title="Pindai folder untuk merelink video utama dan semua sudut kamera sekaligus">
        <FolderSymlink size={13} />
        <span>Relink Folder Massal</span>
      </button>
      <div class="pd-divider"></div>
      <button type="button" class="pd-item" onclick={openShiftTimesModal} title="Geser timestamp seluruh tag beberapa detik (misal untuk menyelaraskan rekaman)">
        <Clock size={13} />
        <span>Geser Waktu Semua Tag...</span>
      </button>
      <div class="pd-divider"></div>
      <button type="button" class="pd-item pd-danger" onclick={handleCloseProject}>
        <XCircle size={13} />
        <span>Tutup Proyek Aktif</span>
      </button>
      <div class="pd-divider"></div>
      <button type="button" class="pd-item" disabled={isCheckingUpdate} onclick={handleManualCheckUpdate}>
        <RefreshCw size={13} />
        <span>{isCheckingUpdate ? "Memeriksa Update..." : "Cek Update Aplikasi"}</span>
      </button>
      <button
        type="button"
        class="pd-item"
        onclick={() => {
          isProjectMenuOpen = false;
          isAboutOpen = true;
        }}
      >
        <Info size={13} />
        <span>Tentang Aplikasi</span>
        <kbd>v{appVersion}</kbd>
      </button>
      <button
        type="button"
        class="pd-item"
        onclick={() => {
          isProjectMenuOpen = false;
          openDonateModal("manual");
        }}
      >
        <Heart size={13} />
        <span>Dukung / Donasi (QRIS)</span>
      </button>

      {#if projectStore.lastAutoSaveAt}
        <div class="pd-autosave-note">Auto-save terakhir: {projectStore.lastAutoSaveAt}</div>
      {/if}

      {#if projectStore.recentProjects.length > 0}
        <div class="pd-divider"></div>
        <div class="pd-sec-label">TERAKHIR DIBUKA</div>
        {#each projectStore.recentProjects.slice(0, 6) as rec (rec.filePath)}
          <button
            type="button"
            class="pd-recent-item"
            onclick={() => handleOpenRecent(rec.filePath)}
            title={rec.filePath}
          >
            <Clock size={12} />
            <span class="pd-rec-title">{rec.title}</span>
            <span class="pd-rec-meta">{rec.matchKind === "training" ? "Lat" : "Laga"} · {rec.tagCount}</span>
          </button>
        {/each}
      {/if}
    </div>
  {/if}

  {#if saveToast || projectStore.audioCompatNotice}
    <div class="save-toast" class:err={Boolean(saveToast && saveToastTone === "err")} role="status">
      {saveToast || projectStore.audioCompatNotice}
    </div>
  {/if}

  {#if projectStore.videoMissing}
    <div class="missing-video-banner" role="alert">
      <div class="mvb-left">
        <AlertTriangle size={14} />
        <span>
          Video pertandingan tidak ditemukan di path tersimpan (<code>{projectStore.videoFilePath}</code>). Klip, label, dan telestrasi tetap aman.
        </span>
      </div>
      <div class="mvb-actions">
        <button type="button" class="mvb-btn" onclick={handleRelinkVideo}>
          <Link2 size={12} />
          <span>Cari File Video</span>
        </button>
        <button type="button" class="mvb-btn secondary" onclick={handleRelinkFolderMassal} title="Pilih folder untuk memindai dan merelink semua video & sudut kamera secara otomatis">
          <FolderSymlink size={12} />
          <span>Relink Folder Massal</span>
        </button>
      </div>
    </div>
  {/if}

  <!-- WORKSPACE VIEWPORT -->
  <main class="app-workspace">
    {#if projectStore.stage === "hub"}
      <ProjectHub
        {appVersion}
        onOpenTeamDatabase={() => (isTeamDbOpen = true)}
        onOpenSeasonAnalytics={() => (isSeasonAnalyticsOpen = true)}
        onOpenAbout={() => (isAboutOpen = true)}
        onOpenDonate={() => openDonateModal("manual")}
        onOpenArfLabs={openArfLabs}
      />
    {:else if projectStore.stage === "tagging"}
      <MatchTaggingWorkspace />
    {:else if projectStore.stage === "telestrator"}
      <TelestrationStudio />
    {:else if projectStore.stage === "playlist_export"}
      <PlaylistExportHub
        onOpenPresentation={() => (isPresentationOpen = true)}
      />
    {:else if projectStore.stage === "coachboard"}
      {#await import("$lib/components/TacticalBoard.svelte") then { default: TacticalBoard }}
        <TacticalBoard />
      {/await}
    {/if}
  </main>

  <!-- MODAL DIALOGS FOR KILLER FEATURES (LAZY-LOADED) -->
  {#if isHeatmapOpen}
    {#await import("$lib/components/FutsalHeatmapModal.svelte") then { default: FutsalHeatmapModal }}
      <FutsalHeatmapModal
        isOpen={isHeatmapOpen}
        onClose={() => (isHeatmapOpen = false)}
      />
    {/await}
  {/if}

  {#if isWhatsAppOpen}
    {#await import("$lib/components/WhatsAppPlayerExporterModal.svelte") then { default: WhatsAppPlayerExporterModal }}
      <WhatsAppPlayerExporterModal
        isOpen={isWhatsAppOpen}
        onClose={() => (isWhatsAppOpen = false)}
      />
    {/await}
  {/if}

  {#if isPresentationOpen}
    {#await import("$lib/components/PresentationStudioModal.svelte") then { default: PresentationStudioModal }}
      <PresentationStudioModal
        isOpen={isPresentationOpen}
        onClose={() => (isPresentationOpen = false)}
        onNavigateStage={(stage) => {
          isPresentationOpen = false;
          projectStore.setStage(stage);
        }}
      />
    {/await}
  {/if}

  {#if isTeamDbOpen}
    {#await import("$lib/components/TeamDatabaseModal.svelte") then { default: TeamDatabaseModal }}
      <TeamDatabaseModal
        isOpen={isTeamDbOpen}
        onClose={() => (isTeamDbOpen = false)}
      />
    {/await}
  {/if}

  {#if isSeasonAnalyticsOpen}
    {#await import("$lib/components/SeasonAnalyticsModal.svelte") then { default: SeasonAnalyticsModal }}
      <SeasonAnalyticsModal
        isOpen={isSeasonAnalyticsOpen}
        onClose={() => (isSeasonAnalyticsOpen = false)}
      />
    {/await}
  {/if}

  {#if isShiftTimesOpen}
    {#await import("$lib/components/ShiftActionTimesModal.svelte") then { default: ShiftActionTimesModal }}
      <ShiftActionTimesModal
        isOpen={isShiftTimesOpen}
        playheadTime={projectStore.currentTime}
        onClose={() => (isShiftTimesOpen = false)}
        onApplied={(count, delta) => {
          showSaveToast(`Berhasil menggeser ${count} tag sebesar ${delta >= 0 ? '+' : ''}${delta.toFixed(1)}s`);
        }}
      />
    {/await}
  {/if}

  {#if isEditMetaOpen}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <div class="meta-modal-backdrop" role="presentation" onclick={() => (isEditMetaOpen = false)}>
      <div class="meta-modal-card" role="dialog" tabindex="-1" onclick={(e) => e.stopPropagation()}>
        <h3>Edit Info Pertandingan / Sesi</h3>
        <label class="mm-field">
          <span>Judul Pertandingan / Sesi</span>
          <input type="text" bind:value={metaTitle} placeholder="Misal: Futsal Pro vs Blacksteel" />
        </label>
        <div class="mm-row">
          <label class="mm-field">
            <span>Jenis Sesi</span>
            <select bind:value={metaKind}>
              <option value="match">Pertandingan</option>
              <option value="training">Latihan</option>
            </select>
          </label>
          <label class="mm-field">
            <span>Tanggal</span>
            <input type="date" bind:value={metaDate} />
          </label>
        </div>
        <label class="mm-field">
          <span>Kompetisi / Turnamen</span>
          <input type="text" bind:value={metaComp} placeholder="Opsional: Pro Futsal League..." />
        </label>
        <div class="mm-actions">
          <button type="button" class="mm-btn" onclick={() => (isEditMetaOpen = false)}>Batal</button>
          <button type="button" class="mm-btn primary" onclick={saveEditMeta}>Simpan Info</button>
        </div>
      </div>
    </div>
  {/if}

  {#if isAboutOpen}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <div class="meta-modal-backdrop" role="presentation" onclick={() => (isAboutOpen = false)}>
      <div class="meta-modal-card about-modal-card" role="dialog" aria-label="Tentang Aplikasi" tabindex="-1" onclick={(e) => e.stopPropagation()}>
        <div class="about-hero">
          <img src="/logo.png" alt="ARF FutsalTag" class="about-logo" />
          <div class="about-title-group">
            <div class="about-title-row">
              <h3>ARF FutsalTag</h3>
              <span class="about-ver-pill">v{appVersion}</span>
            </div>
            <p class="about-sub">Futsal Video Analyser, Telestrator &amp; Tactical Board</p>
          </div>
        </div>

        <div class="about-specs">
          <div class="about-spec-item">
            <span class="about-spec-lbl">AI Tracking</span>
            <span class="about-spec-val">YOLO26-S &amp; Seg (ONNX)</span>
          </div>
          <div class="about-spec-item">
            <span class="about-spec-lbl">Mesin Video</span>
            <span class="about-spec-val">FFmpeg Offline</span>
          </div>
          <div class="about-spec-item">
            <span class="about-spec-lbl">Transkripsi</span>
            <span class="about-spec-val">Whisper Offline</span>
          </div>
        </div>

        <button
          type="button"
          class="about-powered-card"
          onclick={openArfLabs}
          title="Kunjungi https://arflabs.web.id"
        >
          <div class="about-powered-left">
            <span class="about-powered-label">Powered by</span>
            <strong class="about-powered-brand">ARF Labs</strong>
          </div>
          <span class="about-powered-url">
            <span>arflabs.web.id</span>
            <ExternalLink size={12} />
          </span>
        </button>

        <div class="about-license-box">
          <div class="about-license-title">Lisensi: GNU AGPL-3.0 (100% Gratis &amp; Open-Source)</div>
          <div class="about-license-attr">
            Komponen pihak ketiga: Ultralytics YOLO26 (AGPL-3.0) · FFmpeg (GPL) · ONNX Runtime (MIT) · Whisper.cpp (MIT) · U2NetP (Apache-2.0) · Tauri (MIT/Apache-2.0).
          </div>
        </div>

        <div class="mm-actions">
          <button
            type="button"
            class="mm-btn donate-accent"
            onclick={() => {
              isAboutOpen = false;
              openDonateModal("manual");
            }}
          >
            <Heart size={13} />
            <span>Donasi QRIS</span>
          </button>
          <button type="button" class="mm-btn" disabled={isCheckingUpdate} onclick={handleManualCheckUpdate}>
            {isCheckingUpdate ? "Memeriksa..." : "Cek Update"}
          </button>
          <button type="button" class="mm-btn primary" onclick={() => (isAboutOpen = false)}>Tutup</button>
        </div>
      </div>
    </div>
  {/if}

  {#if isDonateOpen}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <div class="meta-modal-backdrop" role="presentation" onclick={closeDonateModal}>
      <div class="meta-modal-card donate-modal-card" role="dialog" aria-label="Dukung ARF FutsalTag" tabindex="-1" onclick={(e) => e.stopPropagation()}>
        <div class="donate-head">
          {#if donateModalReason === "export"}
            <span class="donate-export-pill">
              Ekspor MP4 #{projectStore.lastExportCountForDonate} Berhasil!
            </span>
          {/if}
          <div class="donate-title-row">
            <Heart size={16} class="donate-heart-icon" />
            <h3>Dukung ARF FutsalTag</h3>
          </div>
          <p class="donate-sub">
            {#if donateModalReason === "export"}
              Terima kasih telah menggunakan ARF FutsalTag! Jika aplikasi ini membantu tim Anda, donasi sukarela mendukung perawatan, rilis pembaruan, dan riset fitur baru.
            {:else}
              ARF FutsalTag 100% gratis &amp; open-source (AGPL-3.0). Donasi sukarela membantu biaya perawatan, rilis pembaruan, dan riset fitur baru.
            {/if}
          </p>
        </div>

        <div class="donate-qris-wrap">
          <img
            src="/qris-arflabs.png"
            alt="QRIS GoPay Merchant ARF LABS"
            class="donate-qris-img"
          />
        </div>

        <p class="donate-caption">
          QRIS GoPay Merchant — <strong>ARF LABS</strong> · Bisa di-scan dari GoPay, DANA, OVO, ShopeePay, dan semua m-banking.
        </p>

        {#if donateModalReason === "startup"}
          <label class="donate-snooze-row">
            <input type="checkbox" bind:checked={hideStartupDonate30d} />
            <span>Sembunyikan saat buka aplikasi (30 hari)</span>
          </label>
        {/if}

        <div class="mm-actions">
          <button type="button" class="mm-btn" onclick={openArfLabs}>
            <ExternalLink size={12} />
            <span>arflabs.web.id</span>
          </button>
          <button type="button" class="mm-btn primary" onclick={closeDonateModal}>
            {donateModalReason === "export"
              ? "Lanjutkan"
              : donateModalReason === "startup"
                ? "Lewati"
                : "Tutup"}
          </button>
        </div>
      </div>
    </div>
  {/if}

  {#if showSplash && !isProjectorWindow}
    <div
      class="app-splash"
      class:leaving={isSplashLeaving}
      role="button"
      tabindex="0"
      aria-label="Lewati intro ARF FutsalTag"
      onclick={() => dismissSplash(true)}
      onkeydown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          dismissSplash(true);
        }
      }}
    >
      <div class="splash-card">
        <img src="/logo.png" alt="ARF FutsalTag" class="splash-logo" />
        <div class="splash-brand-row">
          <h2>ARF FutsalTag</h2>
          <span class="about-ver-pill">v{appVersion}</span>
        </div>
        <p class="splash-sub">Futsal Video Analyser, Telestrator &amp; Tactical Board</p>
        <div class="splash-progress-track">
          <div class="splash-progress-fill"></div>
        </div>
        <div class="splash-footer">Powered by <strong>ARF Labs</strong></div>
        <span class="splash-hint">Klik atau tekan Esc untuk lewati</span>
      </div>
    </div>
  {/if}

  {#if availableUpdate}
    <div class="update-toast" role="status">
      <div class="ut-head">
        <RefreshCw size={14} class={isInstallingUpdate ? "ut-spin" : ""} />
        <strong>Update v{availableUpdate.version} tersedia</strong>
      </div>
      {#if availableUpdate.body}
        <p class="ut-body">{availableUpdate.body}</p>
      {/if}
      {#if isInstallingUpdate}
        <div class="ut-progress-wrap">
          <div class="ut-progress-bar" style="width: {updateProgress}%"></div>
        </div>
        <span class="ut-status">Mengunduh update... {updateProgress}%</span>
      {:else}
        {#if updateError}
          <span class="ut-err">{updateError}</span>
        {/if}
        <div class="ut-actions">
          <button type="button" class="mm-btn primary" onclick={handleInstallUpdate}>
            Update &amp; Restart
          </button>
          <button type="button" class="mm-btn" onclick={() => (availableUpdate = null)}>
            Nanti
          </button>
        </div>
      {/if}
    </div>
  {/if}
</div>
{/if}

<style>
  :global(body, html) {
    margin: 0;
    padding: 0;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background-color: #060b14;
    font-family:
      Inter,
      system-ui,
      -apple-system,
      BlinkMacSystemFont,
      "Segoe UI",
      Roboto,
      sans-serif;
  }

  .app-container {
    display: flex;
    flex-direction: column;
    width: 100vw;
    height: 100vh;
    overflow: hidden;
    background-color: #060b14;
    background-image: radial-gradient(
        ellipse 80% 50% at 50% -20%,
        rgba(14, 165, 233, 0.08),
        transparent 70%
      ),
      radial-gradient(
        ellipse 50% 50% at 90% 100%,
        rgba(37, 99, 235, 0.05),
        transparent 70%
      );
  }

  /* UNIFIED HEADER (DEEP SAPPHIRE BROADCAST) */
  .app-header {
    height: 44px;
    min-height: 44px;
    background: linear-gradient(180deg, #0b172a 0%, #070e1c 100%);
    border-bottom: 1px solid #1a355d;
    box-shadow: 0 4px 20px -2px rgba(2, 6, 23, 0.8);
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 10px;
    box-sizing: border-box;
    overflow: visible;
    position: relative;
    z-index: 60;
    flex-shrink: 0;
  }

  /* BRAND (LOGO ONLY) */
  .brand {
    display: flex;
    align-items: center;
    background: transparent;
    border: none;
    padding: 0;
    user-select: none;
    cursor: pointer;
    flex-shrink: 0;
    transition: opacity 0.15s;
  }

  .brand:hover {
    opacity: 0.9;
  }

  .brand-logo {
    width: 30px;
    height: 30px;
    object-fit: contain;
    display: block;
    flex-shrink: 0;
    filter: drop-shadow(0 1px 6px rgba(0, 0, 0, 0.45));
  }

  .tab-counter-badge {
    font-size: 9px;
    font-weight: 800;
    color: #060b14;
    background-color: #38bdf8;
    padding: 1px 5px;
    border-radius: 8px;
    margin-left: 2px;
  }

  /* STAGE DROPDOWN TRIGGER (OPSI A) */
  .stage-trigger {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    background: linear-gradient(135deg, rgba(2, 132, 199, 0.28), rgba(37, 99, 235, 0.36));
    border: 1px solid #38bdf8;
    color: #ffffff;
    padding: 4px 8px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 700;
    white-space: nowrap;
    flex-shrink: 0;
    cursor: pointer;
    box-shadow: 0 0 10px rgba(56, 189, 248, 0.2);
    transition: all 0.15s ease;
    user-select: none;
  }

  .stage-trigger:hover {
    background: linear-gradient(135deg, rgba(2, 132, 199, 0.42), rgba(37, 99, 235, 0.5));
  }

  .stage-trigger.coach-active {
    background: linear-gradient(135deg, rgba(16, 185, 129, 0.28), rgba(6, 78, 59, 0.45));
    border-color: #34d399;
    box-shadow: 0 0 10px rgba(52, 211, 153, 0.22);
  }

  .stage-trigger-label {
    line-height: 1;
  }

  /* MIDDLE WORKSPACE CONTROL SLOT */
  .header-workspace-slot {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    overflow: visible;
  }

  .header-slot-sep {
    width: 1px;
    height: 20px;
    background: #1a355d;
    flex-shrink: 0;
    margin-right: 2px;
  }

  /* RIGHT TOOLBAR GROUP */
  .header-right-group {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  /* PROJECT IO */
  .header-badges {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-shrink: 0;
  }

  .btn-header-io {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    background: #09172c;
    color: #93c5fd;
    border: 1px solid #1a355d;
    padding: 4px 8px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 700;
    white-space: nowrap;
    flex-shrink: 0;
    cursor: pointer;
    transition: all 0.15s ease;
  }

  .btn-theme-toggle {
    padding: 5px 7px;
  }

  .btn-header-io:hover {
    background: #0e274d;
    color: #38bdf8;
    border-color: #38bdf8;
    box-shadow: 0 0 10px rgba(56, 189, 248, 0.25);
  }

  .btn-pro-menu {
    background: rgba(168, 85, 247, 0.14);
    border-color: rgba(192, 132, 252, 0.42);
    color: #e9d5ff;
  }

  .btn-pro-menu:hover {
    background: rgba(168, 85, 247, 0.28);
    border-color: #c084fc;
    color: #ffffff;
    box-shadow: 0 0 10px rgba(168, 85, 247, 0.3);
  }

  .btn-io-save {
    background: linear-gradient(
      135deg,
      rgba(2, 132, 199, 0.25),
      rgba(30, 64, 175, 0.25)
    );
    border-color: rgba(56, 189, 248, 0.4);
    color: #38bdf8;
  }

  .btn-io-save:hover {
    background: linear-gradient(135deg, #0284c7, #2563eb);
    color: #ffffff;
  }

  .pro-dropdown {
    right: 162px;
    width: 268px;
  }

  .stage-dropdown {
    left: 46px;
    right: auto;
    width: 215px;
    z-index: 330;
  }

  .stage-item.active {
    background: rgba(56, 189, 248, 0.16);
    color: #38bdf8;
  }

  .pd-autosave-note {
    font-size: 10px;
    color: #64748b;
    padding: 4px 9px 2px;
    font-family: var(--ft-font-mono);
  }

  .pro-item-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    flex: 1;
    gap: 1px;
  }

  .pro-item-title {
    font-size: 11.5px;
    font-weight: 700;
    color: #f1f5f9;
    line-height: 1.2;
  }

  .pro-item-sub {
    font-size: 10px;
    font-weight: 500;
    color: #94a3b8;
    line-height: 1.2;
  }

  :global(.pt-sky) { color: #38bdf8; flex-shrink: 0; }
  :global(.pt-amber) { color: #fbbf24; flex-shrink: 0; }
  :global(.pt-purple) { color: #c084fc; flex-shrink: 0; }
  :global(.pt-orange) { color: #fb923c; flex-shrink: 0; }
  :global(.pt-emerald) { color: #34d399; flex-shrink: 0; }

  @media (max-width: 1024px) {
    .app-header {
      height: auto;
      min-height: 44px;
      flex-wrap: wrap;
      padding: 6px 10px;
      row-gap: 6px;
    }

    .header-workspace-slot {
      order: 3;
      flex: 1 1 100%;
    }

    .header-slot-sep {
      display: none;
    }

    .header-right-group {
      margin-left: auto;
      flex-wrap: wrap;
      gap: 6px;
    }
  }

  @media (max-width: 768px) {
    .app-container {
      height: auto;
      min-height: 100vh;
      overflow-y: auto;
      overflow-x: hidden;
    }

    .app-workspace {
      overflow-y: auto;
      overflow-x: hidden;
    }

    .stage-trigger,
    .btn-header-io {
      min-height: 36px;
    }

    .header-badges {
      gap: 8px;
    }
  }

  @media (max-width: 640px) {
    .btn-header-io span {
      display: none;
    }
  }

  /* WORKSPACE */
  .app-workspace {
    flex: 1;
    overflow: hidden;
    position: relative;
    background-color: #060b14;
  }

  .dirty-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: #f59e0b;
    display: inline-block;
  }

  .project-dropdown {
    position: fixed;
    top: 46px;
    right: 12px;
    z-index: 320;
    width: 280px;
    background: #0a1426;
    border: 1px solid #1e3b68;
    border-radius: 10px;
    padding: 6px;
    box-shadow: 0 16px 36px rgba(2, 6, 23, 0.85);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .pd-item,
  .pd-recent-item {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    background: transparent;
    border: none;
    border-radius: 6px;
    padding: 7px 9px;
    color: #e2e8f0;
    font-size: 11.5px;
    font-weight: 600;
    cursor: pointer;
    text-align: left;
  }

  .pd-item:hover,
  .pd-recent-item:hover {
    background: #13284b;
    color: #ffffff;
  }

  .pd-item > span:not(.tab-counter-badge),
  .pd-rec-title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pd-item .tab-counter-badge {
    flex: 0 0 auto;
    min-width: 18px;
    padding: 1px 6px;
    text-align: center;
  }

  .pd-item kbd {
    font-size: 9.5px;
    color: #64748b;
    background: #060b14;
    border: 1px solid #1e293b;
    padding: 1px 5px;
    border-radius: 4px;
  }

  .pd-danger {
    color: #fca5a5;
  }

  .pd-divider {
    height: 1px;
    background: #1a355d;
    margin: 4px 2px;
  }

  .pd-sec-label {
    font-size: 9.5px;
    font-weight: 800;
    letter-spacing: 0.08em;
    color: #38bdf8;
    padding: 4px 8px 2px;
  }

  .pd-rec-meta {
    font-size: 9.5px;
    color: #94a3b8;
    flex-shrink: 0;
  }

  .save-toast {
    position: fixed;
    bottom: 16px;
    right: 16px;
    z-index: 330;
    background: #065f46;
    border: 1px solid #10b981;
    color: #ecfdf5;
    font-size: 12px;
    font-weight: 700;
    padding: 8px 14px;
    border-radius: 8px;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.6);
  }

  .save-toast.err {
    background: #7f1d1d;
    border-color: #ef4444;
    color: #fecaca;
  }

  .missing-video-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 6px 14px;
    background: rgba(120, 53, 15, 0.45);
    border-bottom: 1px solid #d97706;
    color: #fde68a;
    font-size: 11.5px;
  }

  .mvb-left {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .mvb-left code {
    font-size: 10.5px;
    color: #fef3c7;
  }

  .mvb-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .mvb-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    background: #d97706;
    border: 1px solid #f59e0b;
    color: #ffffff;
    font-size: 11px;
    font-weight: 800;
    padding: 4px 10px;
    border-radius: 6px;
    cursor: pointer;
    white-space: nowrap;
  }

  .mvb-btn.secondary {
    background: #0284c7;
    border-color: #38bdf8;
  }

  .mvb-btn.secondary:hover {
    background: #0369a1;
  }

  .meta-modal-backdrop {
    position: fixed;
    inset: 0;
    z-index: 340;
    background: rgba(2, 6, 23, 0.78);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 16px;
  }

  .meta-modal-card {
    width: 100%;
    max-width: 420px;
    background: #0b1629;
    border: 1px solid #1e3b68;
    border-radius: 12px;
    padding: 18px;
    color: #f8fafc;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .meta-modal-card h3 {
    margin: 0;
    font-size: 15px;
    font-weight: 800;
  }

  .mm-row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
  }

  .mm-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 11px;
    font-weight: 700;
    color: #94a3b8;
  }

  .mm-field input,
  .mm-field select {
    background: #060b14;
    border: 1px solid #334155;
    border-radius: 6px;
    color: #f8fafc;
    font-size: 12px;
    padding: 6px 8px;
  }

  .mm-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 4px;
  }

  .mm-btn {
    background: #1e293b;
    border: 1px solid #334155;
    color: #e2e8f0;
    border-radius: 6px;
    padding: 6px 12px;
    font-size: 12px;
    font-weight: 700;
    cursor: pointer;
  }

  .mm-btn.primary {
    background: #0284c7;
    border-color: #38bdf8;
    color: #ffffff;
  }

  .update-toast {
    position: fixed;
    right: 16px;
    bottom: 16px;
    width: 290px;
    z-index: 95;
    background: rgba(11, 22, 41, 0.96);
    border: 1px solid #38bdf8;
    border-radius: 10px;
    padding: 12px 14px;
    color: #f0f6fc;
    box-shadow: 0 10px 28px rgba(2, 6, 23, 0.75);
    display: flex;
    flex-direction: column;
    gap: 8px;
    font-size: 12px;
  }

  .ut-head {
    display: flex;
    align-items: center;
    gap: 7px;
    color: #7dd3fc;
  }

  .ut-body {
    margin: 0;
    font-size: 11px;
    color: #cbd5e1;
    line-height: 1.4;
    max-height: 54px;
    overflow: hidden;
  }

  .ut-progress-wrap {
    height: 6px;
    background: #1e293b;
    border-radius: 999px;
    overflow: hidden;
  }

  .ut-progress-bar {
    height: 100%;
    background: linear-gradient(90deg, #0284c7, #38bdf8);
    transition: width 0.15s ease;
  }

  .ut-status {
    font-size: 11px;
    color: #94a3b8;
  }

  .ut-err {
    font-size: 11px;
    color: #fca5a5;
  }

  .ut-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }

  :global(.ut-spin) {
    animation: ut-rotate 1s linear infinite;
  }

  @keyframes ut-rotate {
    to {
      transform: rotate(360deg);
    }
  }

  .about-modal-card {
    max-width: 410px;
    gap: 14px;
  }

  .about-hero {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .about-logo {
    width: 48px;
    height: 48px;
    border-radius: 10px;
    object-fit: contain;
    flex-shrink: 0;
  }

  .about-title-group {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .about-title-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .about-title-row h3 {
    margin: 0;
    font-size: 17px;
    font-weight: 800;
    color: inherit;
  }

  .about-ver-pill {
    font-size: 11px;
    font-weight: 700;
    padding: 2px 8px;
    border-radius: 999px;
    background: rgba(56, 189, 248, 0.16);
    border: 1px solid rgba(56, 189, 248, 0.45);
    color: #38bdf8;
  }

  .about-sub {
    margin: 0;
    font-size: 11.5px;
    color: #94a3b8;
  }

  .about-specs {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 6px;
  }

  .about-spec-item {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 7px 8px;
    border-radius: 8px;
    border: 1px solid rgba(148, 163, 184, 0.22);
    background: rgba(15, 23, 42, 0.45);
  }

  .about-spec-lbl {
    font-size: 10px;
    color: #94a3b8;
  }

  .about-spec-val {
    font-size: 10.5px;
    font-weight: 700;
    color: #e2e8f0;
  }

  .about-powered-card {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    width: 100%;
    padding: 10px 12px;
    border-radius: 9px;
    border: 1px solid rgba(56, 189, 248, 0.35);
    background: linear-gradient(135deg, rgba(14, 116, 144, 0.2), rgba(30, 58, 138, 0.25));
    color: #f8fafc;
    cursor: pointer;
    transition: border-color 0.15s ease, transform 0.15s ease;
  }

  .about-powered-card:hover {
    border-color: #38bdf8;
    transform: translateY(-1px);
  }

  .about-powered-left {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 1px;
  }

  .about-powered-label {
    font-size: 10px;
    color: #94a3b8;
  }

  .about-powered-brand {
    font-size: 13px;
    font-weight: 800;
    color: #38bdf8;
  }

  .about-powered-url {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 11px;
    font-weight: 600;
    color: #bae6fd;
  }

  .about-license-box {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 8px 10px;
    border-radius: 8px;
    border: 1px solid rgba(148, 163, 184, 0.22);
    background: rgba(15, 23, 42, 0.35);
    font-size: 10.5px;
    line-height: 1.4;
  }

  .about-license-title {
    font-weight: 700;
    color: #e2e8f0;
  }

  .about-license-attr {
    color: #94a3b8;
  }

  .mm-btn.donate-accent {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: #fb7185;
    border-color: rgba(244, 63, 94, 0.4);
  }

  .mm-btn.donate-accent:hover {
    background: rgba(244, 63, 94, 0.14);
    border-color: #fb7185;
  }

  .donate-modal-card {
    max-width: 390px;
  }

  .donate-head {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .donate-title-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .donate-title-row h3 {
    margin: 0;
    font-size: 16px;
    font-weight: 800;
  }

  .donate-title-row :global(.donate-heart-icon) {
    color: #fb7185;
  }

  .donate-sub {
    margin: 0;
    font-size: 11.5px;
    line-height: 1.45;
    color: #94a3b8;
  }

  .donate-qris-wrap {
    display: flex;
    justify-content: center;
    align-items: center;
    padding: 8px;
    border-radius: 12px;
    background: #ffffff;
    border: 1px solid rgba(148, 163, 184, 0.25);
  }

  .donate-qris-img {
    max-height: 360px;
    width: auto;
    max-width: 100%;
    border-radius: 8px;
    display: block;
  }

  .donate-caption {
    margin: 0;
    text-align: center;
    font-size: 11px;
    line-height: 1.4;
    color: #94a3b8;
  }

  .donate-caption strong {
    color: #e2e8f0;
  }

  .donate-snooze-row {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    font-size: 11px;
    color: #94a3b8;
    cursor: pointer;
    align-self: center;
    user-select: none;
  }

  .donate-export-pill {
    align-self: flex-start;
    padding: 2px 9px;
    border-radius: 999px;
    background: rgba(16, 185, 129, 0.16);
    border: 1px solid rgba(16, 185, 129, 0.45);
    color: #6ee7b7;
    font-size: 10.5px;
    font-weight: 700;
  }

  .app-splash {
    position: fixed;
    inset: 0;
    z-index: 9999;
    display: flex;
    align-items: center;
    justify-content: center;
    background:
      radial-gradient(circle at 50% 35%, rgba(14, 165, 233, 0.18), transparent 55%),
      linear-gradient(160deg, #060b14 0%, #0b1628 55%, #07101f 100%);
    opacity: 1;
    transition: opacity 0.26s ease;
    cursor: pointer;
    user-select: none;
  }

  .app-splash.leaving {
    opacity: 0;
    pointer-events: none;
  }

  .splash-card {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    gap: 10px;
    padding: 32px 40px;
    max-width: 440px;
    animation: splashPopIn 0.42s cubic-bezier(0.22, 1, 0.36, 1) both;
  }

  .splash-logo {
    width: 96px;
    height: 96px;
    object-fit: contain;
    border-radius: 22px;
    filter: drop-shadow(0 12px 28px rgba(0, 240, 255, 0.28));
  }

  .splash-brand-row {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 4px;
  }

  .splash-brand-row h2 {
    margin: 0;
    font-size: 26px;
    font-weight: 800;
    letter-spacing: -0.02em;
    color: #f8fafc;
  }

  .splash-sub {
    margin: 0;
    font-size: 12.5px;
    color: #94a3b8;
  }

  .splash-progress-track {
    width: 240px;
    height: 4px;
    margin-top: 8px;
    border-radius: 999px;
    background: rgba(148, 163, 184, 0.2);
    overflow: hidden;
  }

  .splash-progress-fill {
    height: 100%;
    border-radius: 999px;
    background: linear-gradient(90deg, #00f0ff, #38bdf8, #0ea5e9);
    animation: splashFill 1.35s ease-out forwards;
  }

  .splash-footer {
    margin-top: 6px;
    font-size: 11.5px;
    color: #94a3b8;
  }

  .splash-footer strong {
    color: #38bdf8;
    font-weight: 700;
  }

  .splash-hint {
    font-size: 10.5px;
    color: rgba(148, 163, 184, 0.65);
  }

  @keyframes splashPopIn {
    from {
      opacity: 0;
      transform: scale(0.92) translateY(8px);
    }
    to {
      opacity: 1;
      transform: scale(1) translateY(0);
    }
  }

  @keyframes splashFill {
    from {
      width: 0%;
    }
    to {
      width: 100%;
    }
  }
</style>
