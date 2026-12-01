<script lang="ts">
  import { onMount } from 'svelte';
  import { projectStore, isTauriDesktop } from '$lib/stores/projectStore.svelte';
  import type { TelestrationFilterMode } from '$lib/types';
  import {
    FolderOpen,
    RefreshCw,
    Search,
    Sparkles,
    RotateCcw,
    Film,
    ChevronDown,
    Check,
    X,
  } from 'lucide-svelte';

  interface Props {
    compact?: boolean;
    onFilterChange?: () => void;
  }

  type PopKind = 'library' | 'tag' | 'label' | 'player' | 'tel';

  let { compact = false, onFilterChange }: Props = $props();
  let browserFilesEl = $state<HTMLInputElement | null>(null);
  let openMenu = $state<PopKind | null>(null);
  let popQuery = $state('');
  let popPos = $state<{ top: number; left: number }>({ top: 96, left: 16 });
  let popSearchEl = $state<HTMLInputElement | null>(null);

  const matchSources = $derived(projectStore.getAllMatchSources());
  const selectedSources = $derived(
    matchSources.filter(
      (m) => projectStore.clipFilter.matchIds.length === 0 || projectStore.clipFilter.matchIds.includes(m.id)
    )
  );

  const availableTags = $derived.by(() => {
    const counts = new Map<string, { count: number; color: string }>();
    for (const m of selectedSources) {
      for (const t of m.tags) {
        const cur = counts.get(t.category);
        counts.set(t.category, { count: (cur?.count ?? 0) + 1, color: cur?.color || t.color || '#38bdf8' });
      }
    }
    return Array.from(counts.entries()).map(([name, meta]) => ({ name, ...meta }));
  });

  const availableLabels = $derived.by(() => {
    const counts = new Map<string, number>();
    let unlabeled = 0;
    for (const m of selectedSources) {
      for (const t of m.tags) {
        if (!t.labels || t.labels.length === 0) {
          unlabeled += 1;
        } else {
          for (const l of t.labels) {
            counts.set(l.name, (counts.get(l.name) ?? 0) + 1);
          }
        }
      }
    }
    const items = Array.from(counts.entries()).map(([name, count]) => ({ name, count }));
    if (unlabeled > 0) items.push({ name: 'Tanpa Label', count: unlabeled });
    return items;
  });

  const availablePlayers = $derived.by(() => {
    const counts = new Map<string, number>();
    for (const m of selectedSources) {
      for (const t of m.tags) {
        const raw =
          t.playersInvolved && t.playersInvolved.length > 0
            ? t.playersInvolved
            : t.playerLabel
              ? [t.playerLabel]
              : [];
        const unique = new Set(raw.map((p) => projectStore.normalizePlayerLabel(p)).filter(Boolean));
        for (const p of unique) {
          counts.set(p, (counts.get(p) ?? 0) + 1);
        }
      }
    }
    return Array.from(counts.entries()).map(([name, count]) => ({ name, count }));
  });

  const hasActiveFilter = $derived(
    projectStore.clipFilter.matchIds.length > 0 ||
      projectStore.clipFilter.categories.length > 0 ||
      projectStore.clipFilter.labels.length > 0 ||
      projectStore.clipFilter.players.length > 0 ||
      projectStore.clipFilter.telestration !== 'all' ||
      projectStore.clipFilter.searchQuery.trim().length > 0 ||
      Object.keys(projectStore.clipExcludedKeys).length > 0
  );

  const hasActiveChips = $derived(
    projectStore.clipFilter.matchIds.length > 0 ||
      projectStore.clipFilter.categories.length > 0 ||
      projectStore.clipFilter.labels.length > 0 ||
      projectStore.clipFilter.players.length > 0 ||
      projectStore.clipFilter.telestration !== 'all'
  );

  const folderDisplay = $derived.by(() => {
    const p = projectStore.matchLibraryFolder;
    if (!p) return 'Folder Pustaka Default';
    const parts = p.split(/[\\/]/).filter(Boolean);
    return parts.slice(-2).join('/');
  });

  const filteredMatches = $derived.by(() => {
    const q = popQuery.trim().toLowerCase();
    if (!q) return matchSources;
    return matchSources.filter((m) => m.title.toLowerCase().includes(q));
  });

  const filteredTags = $derived.by(() => {
    const q = popQuery.trim().toLowerCase();
    if (!q) return availableTags;
    return availableTags.filter((t) => t.name.toLowerCase().includes(q));
  });

  const filteredLabels = $derived.by(() => {
    const q = popQuery.trim().toLowerCase();
    if (!q) return availableLabels;
    return availableLabels.filter((l) => l.name.toLowerCase().includes(q));
  });

  const filteredPlayers = $derived.by(() => {
    const q = popQuery.trim().toLowerCase();
    if (!q) return availablePlayers;
    return availablePlayers.filter((p) => p.name.toLowerCase().includes(q));
  });

  const telModeLabel = $derived(
    projectStore.clipFilter.telestration === 'with_telestration'
      ? 'Ada Telestrasi'
      : projectStore.clipFilter.telestration === 'without_telestration'
        ? 'Polos'
        : 'Semua'
  );

  function openPopover(kind: PopKind, triggerEl: HTMLElement) {
    if (openMenu === kind) {
      openMenu = null;
      return;
    }
    const rect = triggerEl.getBoundingClientRect();
    popPos = {
      top: Math.min(Math.round(rect.bottom + 6), Math.max(12, window.innerHeight - 310)),
      left: Math.max(8, Math.min(Math.round(rect.left), window.innerWidth - 264)),
    };
    popQuery = '';
    openMenu = kind;
    if (kind !== 'tel') {
      queueMicrotask(() => popSearchEl?.focus());
    }
  }

  // Capture Escape before parent modals handle it so Escape closes only the open filter popover.
  onMount(() => {
    const onCaptureKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && openMenu) {
        e.stopPropagation();
        openMenu = null;
      }
    };
    window.addEventListener('keydown', onCaptureKeyDown, true);
    return () => window.removeEventListener('keydown', onCaptureKeyDown, true);
  });

  async function handlePickFolder() {
    if (isTauriDesktop()) {
      await projectStore.pickMatchLibraryFolder();
      onFilterChange?.();
    } else {
      browserFilesEl?.click();
    }
  }

  async function handleRescan() {
    await projectStore.scanMatchLibrary();
    onFilterChange?.();
  }

  function handleBrowserFiles(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    if (input.files?.length) {
      projectStore.addBrowserMatchFiles(input.files);
      setTimeout(() => onFilterChange?.(), 80);
    }
    input.value = '';
  }

  function toggleFilter(field: 'matchIds' | 'categories' | 'labels' | 'players', val: string) {
    projectStore.toggleClipFilter(field, val);
    onFilterChange?.();
  }

  function clearField(field: 'matchIds' | 'categories' | 'labels' | 'players') {
    projectStore.clipFilter[field] = [];
    onFilterChange?.();
  }

  function setTelMode(mode: TelestrationFilterMode) {
    projectStore.setTelestrationFilter(mode);
    openMenu = null;
    onFilterChange?.();
  }

  function toggleGlobalTel() {
    projectStore.setAllClipsTelestration(!projectStore.globalIncludeTelestration);
    onFilterChange?.();
  }

  function handleReset() {
    projectStore.resetClipFilter();
    openMenu = null;
    onFilterChange?.();
  }
</script>

<div class="clip-filter-bar" class:compact>
  <input
    bind:this={browserFilesEl}
    type="file"
    accept=".futsal,.json"
    multiple
    class="hidden-input"
    onchange={handleBrowserFiles}
  />

  <!-- ROW 1: SEARCH + LIBRARY POPOVER + GLOBAL OUTPUT TOGGLE -->
  <div class="cfb-row">
    <div class="cfb-search">
      <Search size={12} />
      <input
        type="text"
        bind:value={projectStore.clipFilter.searchQuery}
        oninput={() => onFilterChange?.()}
        placeholder="Cari tag, label, pemain..."
      />
    </div>

    <button
      type="button"
      class="cfb-trigger"
      class:active={openMenu === 'library' || projectStore.clipFilter.matchIds.length > 0}
      onclick={(e) => openPopover('library', e.currentTarget)}
      title={projectStore.matchLibraryFolder || 'Pilih folder & pertandingan dari pustaka'}
    >
      <FolderOpen size={11} />
      <span>Pustaka</span>
      {#if projectStore.clipFilter.matchIds.length > 0}
        <span class="cfb-cnt-badge">{projectStore.clipFilter.matchIds.length}</span>
      {/if}
      <ChevronDown size={10} />
    </button>

    <button
      type="button"
      class="cfb-btn output-toggle"
      class:tel-on={projectStore.globalIncludeTelestration}
      onclick={toggleGlobalTel}
      title="Setel semua klip tampil/ekspor dengan telestrasi atau video polos"
    >
      {#if projectStore.globalIncludeTelestration}
        <Sparkles size={11} />
        <span>Output: Telestrasi</span>
      {:else}
        <Film size={11} />
        <span>Output: Polos</span>
      {/if}
    </button>
  </div>

  <!-- ROW 2: COMPACT MULTI-SELECT DROPDOWNS -->
  <div class="cfb-row">
    <button
      type="button"
      class="cfb-trigger"
      class:active={openMenu === 'tag' || projectStore.clipFilter.categories.length > 0}
      disabled={availableTags.length === 0}
      onclick={(e) => openPopover('tag', e.currentTarget)}
      title="Filter kategori Tag (bisa pilih banyak)"
    >
      <span>Tag</span>
      {#if projectStore.clipFilter.categories.length > 0}
        <span class="cfb-cnt-badge">{projectStore.clipFilter.categories.length}</span>
      {/if}
      <ChevronDown size={10} />
    </button>

    <button
      type="button"
      class="cfb-trigger"
      class:active={openMenu === 'label' || projectStore.clipFilter.labels.length > 0}
      disabled={availableLabels.length === 0}
      onclick={(e) => openPopover('label', e.currentTarget)}
      title="Filter Label klip (bisa pilih banyak)"
    >
      <span>Label</span>
      {#if projectStore.clipFilter.labels.length > 0}
        <span class="cfb-cnt-badge">{projectStore.clipFilter.labels.length}</span>
      {/if}
      <ChevronDown size={10} />
    </button>

    <button
      type="button"
      class="cfb-trigger"
      class:active={openMenu === 'player' || projectStore.clipFilter.players.length > 0}
      disabled={availablePlayers.length === 0}
      onclick={(e) => openPopover('player', e.currentTarget)}
      title="Filter Pemain (bisa pilih banyak)"
    >
      <span>Pemain</span>
      {#if projectStore.clipFilter.players.length > 0}
        <span class="cfb-cnt-badge">{projectStore.clipFilter.players.length}</span>
      {/if}
      <ChevronDown size={10} />
    </button>

    <button
      type="button"
      class="cfb-trigger"
      class:active={openMenu === 'tel' || projectStore.clipFilter.telestration !== 'all'}
      onclick={(e) => openPopover('tel', e.currentTarget)}
      title="Filter status coretan telestrasi"
    >
      <span>{telModeLabel}</span>
      <ChevronDown size={10} />
    </button>

    {#if hasActiveFilter}
      <button
        type="button"
        class="cfb-btn reset-btn"
        onclick={handleReset}
        title="Reset semua filter"
        aria-label="Reset semua filter"
      >
        <RotateCcw size={11} />
      </button>
    {/if}
  </div>

  <!-- OPTIONAL ROW 3: SINGLE-LINE ACTIVE CHIPS STRIP -->
  {#if hasActiveChips}
    <div class="cfb-active-strip">
      {#each projectStore.clipFilter.matchIds as mid (mid)}
        {@const matchObj = matchSources.find((m) => m.id === mid)}
        <button type="button" class="cfb-active-chip" onclick={() => toggleFilter('matchIds', mid)}>
          <span>{matchObj ? (matchObj.id === '__active__' ? `Aktif · ${matchObj.title}` : matchObj.title) : mid}</span>
          <X size={10} />
        </button>
      {/each}

      {#each projectStore.clipFilter.categories as cat (cat)}
        {@const tagObj = availableTags.find((t) => t.name === cat)}
        <button type="button" class="cfb-active-chip" onclick={() => toggleFilter('categories', cat)}>
          <span class="chip-dot" style="background-color: {tagObj?.color || '#38bdf8'};"></span>
          <span>{cat}</span>
          <X size={10} />
        </button>
      {/each}

      {#each projectStore.clipFilter.labels as lbl (lbl)}
        <button type="button" class="cfb-active-chip" onclick={() => toggleFilter('labels', lbl)}>
          <span>{lbl}</span>
          <X size={10} />
        </button>
      {/each}

      {#each projectStore.clipFilter.players as ply (ply)}
        <button type="button" class="cfb-active-chip" onclick={() => toggleFilter('players', ply)}>
          <span>{ply}</span>
          <X size={10} />
        </button>
      {/each}

      {#if projectStore.clipFilter.telestration !== 'all'}
        <button type="button" class="cfb-active-chip" onclick={() => setTelMode('all')}>
          <span>{telModeLabel}</span>
          <X size={10} />
        </button>
      {/if}
    </div>
  {/if}
</div>

{#if openMenu}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <div class="cfb-backdrop" onclick={() => (openMenu = null)} role="presentation"></div>
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <div
    class="cfb-popover"
    style="top: {popPos.top}px; left: {popPos.left}px;"
    role="dialog"
    tabindex="-1"
    aria-label="Filter Klip"
    onclick={(e) => e.stopPropagation()}
  >
    {#if openMenu === 'library'}
      <div class="cfb-pop-hdr">
        <span>PUSTAKA PERTANDINGAN</span>
        {#if projectStore.clipFilter.matchIds.length > 0}
          <button type="button" class="cfb-pop-clear" onclick={() => clearField('matchIds')}>
            Semua
          </button>
        {/if}
      </div>
      <div class="cfb-pop-actions">
        <button type="button" class="cfb-btn cfb-pop-action-main" onclick={handlePickFolder} title={projectStore.matchLibraryFolder || 'Pilih folder pustaka .futsal'}>
          <FolderOpen size={11} />
          <span class="cfb-truncate">{folderDisplay}</span>
        </button>
        {#if isTauriDesktop()}
          <button type="button" class="cfb-btn" onclick={handleRescan} disabled={projectStore.matchLibraryLoading} title="Scan ulang folder pustaka .futsal">
            <RefreshCw size={11} class={projectStore.matchLibraryLoading ? 'spin' : ''} />
            <span>{projectStore.matchLibraryLoading ? 'Scan...' : 'Scan'}</span>
          </button>
        {/if}
      </div>
      {#if matchSources.length > 5}
        <div class="cfb-pop-search">
          <Search size={11} />
          <input bind:this={popSearchEl} type="text" bind:value={popQuery} placeholder="Cari pertandingan..." />
        </div>
      {/if}
      <div class="cfb-pop-list">
        {#each filteredMatches as m (m.id)}
          {@const selected = projectStore.clipFilter.matchIds.includes(m.id)}
          <button type="button" class="cfb-pop-item" class:selected onclick={() => toggleFilter('matchIds', m.id)}>
            <span class="cfb-pop-check">{#if selected}<Check size={11} />{/if}</span>
            <span class="cfb-truncate">{m.id === '__active__' ? `Aktif · ${m.title}` : m.title}</span>
            <span class="chip-cnt">{m.tags.length}</span>
          </button>
        {/each}
      </div>
    {:else if openMenu === 'tag'}
      <div class="cfb-pop-hdr">
        <span>PILIH TAG ({availableTags.length})</span>
        {#if projectStore.clipFilter.categories.length > 0}
          <button type="button" class="cfb-pop-clear" onclick={() => clearField('categories')}>
            Bersihkan
          </button>
        {/if}
      </div>
      <div class="cfb-pop-search">
        <Search size={11} />
        <input bind:this={popSearchEl} type="text" bind:value={popQuery} placeholder="Cari tag..." />
      </div>
      <div class="cfb-pop-list">
        {#each filteredTags as t (t.name)}
          {@const selected = projectStore.clipFilter.categories.includes(t.name)}
          <button type="button" class="cfb-pop-item" class:selected onclick={() => toggleFilter('categories', t.name)}>
            <span class="cfb-pop-check">{#if selected}<Check size={11} />{/if}</span>
            <span class="chip-dot" style="background-color: {t.color};"></span>
            <span class="cfb-truncate">{t.name}</span>
            <span class="chip-cnt">{t.count}</span>
          </button>
        {/each}
        {#if filteredTags.length === 0}
          <div class="cfb-pop-empty">Tidak ada tag yang cocok</div>
        {/if}
      </div>
    {:else if openMenu === 'label'}
      <div class="cfb-pop-hdr">
        <span>PILIH LABEL ({availableLabels.length})</span>
        {#if projectStore.clipFilter.labels.length > 0}
          <button type="button" class="cfb-pop-clear" onclick={() => clearField('labels')}>
            Bersihkan
          </button>
        {/if}
      </div>
      <div class="cfb-pop-search">
        <Search size={11} />
        <input bind:this={popSearchEl} type="text" bind:value={popQuery} placeholder="Cari label..." />
      </div>
      <div class="cfb-pop-list">
        {#each filteredLabels as l (l.name)}
          {@const selected = projectStore.clipFilter.labels.includes(l.name)}
          <button type="button" class="cfb-pop-item" class:selected onclick={() => toggleFilter('labels', l.name)}>
            <span class="cfb-pop-check">{#if selected}<Check size={11} />{/if}</span>
            <span class="cfb-truncate">{l.name}</span>
            <span class="chip-cnt">{l.count}</span>
          </button>
        {/each}
        {#if filteredLabels.length === 0}
          <div class="cfb-pop-empty">Tidak ada label yang cocok</div>
        {/if}
      </div>
    {:else if openMenu === 'player'}
      <div class="cfb-pop-hdr">
        <span>PILIH PEMAIN ({availablePlayers.length})</span>
        {#if projectStore.clipFilter.players.length > 0}
          <button type="button" class="cfb-pop-clear" onclick={() => clearField('players')}>
            Bersihkan
          </button>
        {/if}
      </div>
      <div class="cfb-pop-search">
        <Search size={11} />
        <input bind:this={popSearchEl} type="text" bind:value={popQuery} placeholder="Cari pemain..." />
      </div>
      <div class="cfb-pop-list">
        {#each filteredPlayers as p (p.name)}
          {@const selected = projectStore.clipFilter.players.includes(p.name)}
          <button type="button" class="cfb-pop-item" class:selected onclick={() => toggleFilter('players', p.name)}>
            <span class="cfb-pop-check">{#if selected}<Check size={11} />{/if}</span>
            <span class="cfb-truncate">{p.name}</span>
            <span class="chip-cnt">{p.count}</span>
          </button>
        {/each}
        {#if filteredPlayers.length === 0}
          <div class="cfb-pop-empty">Tidak ada pemain yang cocok</div>
        {/if}
      </div>
    {:else if openMenu === 'tel'}
      <div class="cfb-pop-hdr">
        <span>STATUS TELESTRASI</span>
      </div>
      <div class="cfb-pop-list">
        {#each [
          { id: 'all', label: 'Semua Klip' },
          { id: 'with_telestration', label: 'Ada Telestrasi' },
          { id: 'without_telestration', label: 'Polos (Tanpa Telestrasi)' },
        ] as opt (opt.id)}
          {@const selected = projectStore.clipFilter.telestration === opt.id}
          <button type="button" class="cfb-pop-item" class:selected onclick={() => setTelMode(opt.id as TelestrationFilterMode)}>
            <span class="cfb-pop-check">{#if selected}<Check size={11} />{/if}</span>
            <span class="cfb-truncate">{opt.label}</span>
          </button>
        {/each}
      </div>
    {/if}
  </div>
{/if}

<style>
  .hidden-input {
    display: none;
  }

  .clip-filter-bar {
    background: #081020;
    border: 1px solid #163056;
    border-radius: 10px;
    padding: 8px 10px;
    display: flex;
    flex-direction: column;
    gap: 5px;
    flex-shrink: 0;
  }

  .clip-filter-bar.compact {
    border-radius: 10px;
    background: #071022;
    padding: 7px 9px;
    gap: 5px;
  }

  .cfb-row {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
  }

  .cfb-btn,
  .cfb-trigger {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    background: #0f172a;
    border: 1px solid #243b61;
    color: #cbd5e1;
    font-size: 10px;
    font-weight: 700;
    padding: 4px 7px;
    border-radius: 6px;
    cursor: pointer;
    white-space: nowrap;
    flex-shrink: 0;
  }

  .cfb-btn:hover:not(:disabled),
  .cfb-trigger:hover:not(:disabled) {
    border-color: #38bdf8;
    color: #ffffff;
  }

  .cfb-trigger:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .cfb-trigger.active {
    background: rgba(2, 132, 199, 0.25);
    border-color: #38bdf8;
    color: #e0f2fe;
  }

  .cfb-cnt-badge {
    font-size: 9px;
    font-weight: 800;
    background: #38bdf8;
    color: #060b14;
    padding: 0 4px;
    border-radius: 999px;
    line-height: 1.35;
  }

  .chip-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex-shrink: 0;
  }

  .chip-cnt {
    font-size: 9px;
    opacity: 0.78;
    background: rgba(15, 23, 42, 0.55);
    padding: 0 4px;
    border-radius: 4px;
    flex-shrink: 0;
  }

  .cfb-search {
    flex: 1;
    min-width: 105px;
    display: flex;
    align-items: center;
    gap: 5px;
    background: #0f172a;
    border: 1px solid #243b61;
    border-radius: 6px;
    padding: 4px 7px;
    color: #64748b;
  }

  .cfb-search input {
    width: 100%;
    background: transparent;
    border: none;
    outline: none;
    color: #f8fafc;
    font-size: 10.5px;
  }

  .output-toggle.tel-on {
    border-color: #38bdf8;
    color: #38bdf8;
    background: rgba(2, 132, 199, 0.16);
  }

  .reset-btn {
    border-color: #7f1d1d;
    color: #fca5a5;
    padding: 4px 6px;
  }

  .cfb-active-strip {
    display: flex;
    align-items: center;
    gap: 4px;
    overflow-x: auto;
    scrollbar-width: none;
    padding-top: 1px;
  }

  .cfb-active-strip::-webkit-scrollbar {
    display: none;
  }

  .cfb-active-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    background: rgba(2, 132, 199, 0.22);
    border: 1px solid rgba(56, 189, 248, 0.55);
    color: #e0f2fe;
    font-size: 9.5px;
    font-weight: 700;
    padding: 2px 6px;
    border-radius: 999px;
    cursor: pointer;
    white-space: nowrap;
    flex-shrink: 0;
  }

  .cfb-active-chip:hover {
    background: rgba(239, 68, 68, 0.2);
    border-color: #ef4444;
    color: #fecaca;
  }

  .cfb-backdrop {
    position: fixed;
    inset: 0;
    z-index: 410;
    background: transparent;
  }

  .cfb-popover {
    position: fixed;
    z-index: 420;
    width: 256px;
    max-height: 295px;
    background: #0a1426;
    border: 1px solid #1e3b68;
    border-radius: 9px;
    padding: 7px;
    box-shadow: 0 16px 36px rgba(2, 6, 23, 0.88);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .cfb-pop-hdr {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 9px;
    font-weight: 900;
    letter-spacing: 0.08em;
    color: #38bdf8;
    padding: 0 2px;
  }

  .cfb-pop-clear {
    background: transparent;
    border: none;
    color: #fca5a5;
    font-size: 9.5px;
    font-weight: 700;
    cursor: pointer;
    padding: 0;
  }

  .cfb-pop-clear:hover {
    text-decoration: underline;
  }

  .cfb-pop-actions {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .cfb-pop-action-main {
    flex: 1;
    min-width: 0;
    justify-content: flex-start;
  }

  .cfb-pop-search {
    display: flex;
    align-items: center;
    gap: 5px;
    background: #060b14;
    border: 1px solid #1e3b68;
    border-radius: 6px;
    padding: 4px 7px;
    color: #64748b;
  }

  .cfb-pop-search input {
    width: 100%;
    background: transparent;
    border: none;
    outline: none;
    color: #f8fafc;
    font-size: 10.5px;
  }

  .cfb-pop-list {
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: 210px;
  }

  .cfb-pop-item {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    text-align: left;
    background: transparent;
    border: 1px solid transparent;
    border-radius: 6px;
    padding: 5px 6px;
    color: #cbd5e1;
    font-size: 10.5px;
    font-weight: 600;
    cursor: pointer;
  }

  .cfb-pop-item:hover {
    background: #13284b;
    color: #ffffff;
  }

  .cfb-pop-item.selected {
    background: rgba(2, 132, 199, 0.22);
    border-color: rgba(56, 189, 248, 0.45);
    color: #ffffff;
  }

  .cfb-pop-check {
    width: 14px;
    height: 14px;
    border-radius: 4px;
    border: 1px solid #334155;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    color: #38bdf8;
  }

  .cfb-pop-item.selected .cfb-pop-check {
    background: #0284c7;
    border-color: #38bdf8;
    color: #ffffff;
  }

  .cfb-truncate {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .cfb-pop-empty {
    font-size: 10.5px;
    color: #64748b;
    text-align: center;
    padding: 12px 6px;
  }

  :global(.spin) {
    animation: cfb-spin 0.9s linear infinite;
  }

  @keyframes cfb-spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
