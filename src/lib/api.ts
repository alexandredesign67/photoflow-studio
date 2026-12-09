import { invoke } from "@tauri-apps/api/core";

export type AppStatus = {
  catalogPath: string | null;
  defaultCatalogPath: string;
  defaultLibraryPath: string;
  importRunning: boolean;
  version: string;
};

export type CatalogStats = {
  photos: number;
  raw: number;
  folders: number;
  events: number;
  total_bytes: number;
  missing: number;
  duplicate_groups: number;
  picked: number;
  rejected: number;
};

export type FolderRemovalInfo = { path: string; photos: number; edited: number; marked: number };
export type FolderRow = { id: string; path: string; managed: boolean; added_at: string; photo_count: number; missing_count: number };
export type EventRow = { id: string; name: string; event_date: string | null; location: string; photo_count: number };

export type PhotoRow = {
  id: string;
  folder_id: string;
  abs_path: string;
  file_name: string;
  format: string;
  is_raw: boolean;
  size_bytes: number;
  capture_time: string | null;
  camera_model: string | null;
  lens: string | null;
  iso: number | null;
  exposure_time: string | null;
  f_number: number | null;
  focal_length: number | null;
  width: number | null;
  height: number | null;
  rating: number;
  flag: number;
  event_id: string | null;
  missing: boolean;
  content_hash: string;
  thumb_path: string | null;
  preview_path: string | null;
  edit_version: number | null;
};

export type CurvePoint = [number, number];
export type ToneCurve = { rgb: CurvePoint[]; r: CurvePoint[]; g: CurvePoint[]; b: CurvePoint[] };
/** Faixas: vermelho, laranja, amarelo, verde, azul-piscina, azul, púrpura, magenta. */
export type HslMix = { hue: number[]; sat: number[]; lum: number[] };
export type Wheel = { hue: number; sat: number; lum: number };
export type ColorGrade = { shadows: Wheel; midtones: Wheel; highlights: Wheel; global: Wheel; blending: number; balance: number };
export type Sharpening = { amount: number; radius: number; detail: number; masking: number };
export type NoiseReduction = { luminance: number; lumDetail: number; lumContrast: number; color: number; colorDetail: number; colorSmoothness: number };
export type DevelopParams = {
  version: number;
  temp: number;
  tint: number;
  exposure: number;
  contrast: number;
  highlights: number;
  shadows: number;
  whites: number;
  blacks: number;
  vibrance: number;
  saturation: number;
  curve: ToneCurve;
  hsl: HslMix;
  grading: ColorGrade;
  sharpening: Sharpening;
  noise: NoiseReduction;
};
export type DevelopOpen = { params: DevelopParams; version: number | null; width: number; height: number; fullWidth: number; fullHeight: number; isRaw: boolean };
export type EditRow = { version: number; params: DevelopParams; label: string; created_at: string };
export type PresetRow = { id: string; name: string; group_name: string; params: DevelopParams; created_at: string };
export type PresetImportResult = {
  file: string;
  ok: boolean;
  name: string;
  group: string;
  source: string;
  ignored: string[];
  error: string | null;
};

export type PreviewProgress = { total: number; done: number; errors: number };
export type PreviewReport = { generated: number; errors: [string, string][]; durationMs: number; cancelled: boolean };

export type PhotoQuery = {
  folderId?: string;
  eventId?: string;
  search?: string;
  onlyDuplicates?: boolean;
  /** -1 rejeitadas, 0 sem marca, 1 selecionadas */
  flag?: -1 | 0 | 1;
  minRating?: number;
  unrated?: boolean;
  excludeRejected?: boolean;
  sort?: "capture" | "name" | "imported" | "size";
  offset?: number;
  limit?: number;
};

export type CullCounts = { total: number; picked: number; rejected: number; unflagged: number; rated: number };

export type ExportSettings = {
  format: "jpeg";
  quality: number;
  resize: { mode: "long_edge" | "short_edge" | "width" | "height"; pixels: number } | null;
  allow_upscale: boolean;
  watermark: boolean;
  color_space: "sRGB";
  metadata: { exif: boolean; iptc: boolean; xmp: boolean; strip_gps: boolean };
  rename: string;
  dpi: number;
  sharpen: { target: "screen" | "matte" | "glossy"; amount: "low" | "standard" | "high" } | null;
  max_kb: number | null;
};
export type ExportProfile = { id: string; name: string; builtin: boolean; settings: ExportSettings };
export type WatermarkConfig = { path: string | null; position: string; scale_pct: number; opacity: number; margin_pct: number };
export type Identity = { author: string; copyright: string };
export type ExportConfig = { watermark: WatermarkConfig; identity: Identity };
export type ExportJob = {
  id: string; profile_name: string; dest_path: string; status: "queued" | "running" | "paused" | "completed" | "failed" | "cancelled" | "interrupted";
  total: number; done: number; failed: number; skipped: number; created_at: string; started_at: string | null; finished_at: string | null;
};
export type ExportProgress = {
  job_id: string; total: number; done: number; failed: number; skipped: number; current: string | null; status: string;
  /** Concluídas desde que o trabalho começou/foi retomado, e o tempo gasto nisso. */
  run_done: number; elapsed_ms: number;
  /** Fotos em paralelo e tempo somado de cada etapa (ms), na ordem de STAGE_NAMES. */
  threads: number; stages_ms: number[];
};

/** Etapas medidas da exportação (mesma ordem do motor). */
export const STAGE_NAMES = ["ler", "decodificar", "redimensionar", "revelar", "nitidez de saída", "codificar", "gravar"];

export type ImportSession = {
  id: string;
  source_path: string;
  mode: "reference" | "copy";
  dest_path: string | null;
  status: string;
  files_found: number;
  files_imported: number;
  duplicates: number;
  errors: number;
  started_at: string;
  duration_ms: number | null;
};

export type ImportOptions = {
  source: string;
  mode: { kind: "reference" } | { kind: "copy"; destRoot: string };
  eventId: string | null;
  recursive: boolean;
  skipDuplicates: boolean;
};

export type ImportProgress = { phase: "scanning" | "processing" | "done"; total: number; processed: number; imported: number; duplicates: number; errors: number };
export type ImportReport = {
  sessionId: string;
  status: string;
  filesFound: number;
  imported: number;
  duplicates: number;
  alreadyInCatalog: number;
  unsupported: number;
  errors: { path: string; message: string }[];
  durationMs: number;
  threads: number;
};

export type DiskInfo = { name: string; mountPoint: string; kind: string; totalBytes: number; availableBytes: number; removable: boolean };
export type HardwareInfo = {
  os: string;
  osVersion: string;
  arch: string;
  cpuBrand: string;
  physicalCores: number;
  logicalCores: number;
  totalMemoryBytes: number;
  availableMemoryBytes: number;
  disks: DiskInfo[];
  suggestedImportThreads: number;
  suggestedRenderThreads: number;
};
export type LiveUsage = { cpuPercent: number; perCorePercent: number[]; usedMemoryBytes: number; totalMemoryBytes: number; processMemoryBytes: number };

export const api = {
  appStatus: () => invoke<AppStatus>("app_status"),
  openCatalog: (path: string) => invoke<string>("open_catalog", { path }),
  closeCatalog: () => invoke<void>("close_catalog"),
  stats: () => invoke<CatalogStats>("catalog_stats"),
  folders: () => invoke<FolderRow[]>("list_folders"),
  folderRemovalInfo: (folderId: string) => invoke<FolderRemovalInfo>("folder_removal_info", { folderId }),
  removeFolder: (folderId: string) => invoke<FolderRemovalInfo>("remove_folder", { folderId }),
  events: () => invoke<EventRow[]>("list_events"),
  createEvent: (name: string, eventDate: string | null, location: string) => invoke<string>("create_event", { name, eventDate, location }),
  assignEvent: (photoIds: string[], eventId: string | null) => invoke<number>("assign_event", { photoIds, eventId }),
  setRating: (photoIds: string[], rating: number) => invoke<number>("set_rating", { photoIds, rating }),
  setFlag: (photoIds: string[], flag: -1 | 0 | 1) => invoke<number>("set_flag", { photoIds, flag }),
  cullCounts: (query: PhotoQuery) => invoke<CullCounts>("cull_counts", { query }),
  developOpen: (photoId: string) => invoke<DevelopOpen>("develop_open", { photoId }),
  /** Histograma (768 contagens: R, G, B) + JPEG da revelação. */
  developRender: async (photoId: string, params: DevelopParams) => {
    const buf = await invoke<ArrayBuffer>("develop_render", { photoId, params });
    return { histogram: new Uint32Array(buf.slice(0, 3072)), jpeg: new Blob([buf.slice(3072)], { type: "image/jpeg" }) };
  },
  /** Região da foto em 100% (zoom 1:1): posição/tamanho efetivos + JPEG. */
  developRenderRegion: async (photoId: string, params: DevelopParams, x: number, y: number, width: number, height: number) => {
    const buf = await invoke<ArrayBuffer>("develop_render_region", { photoId, params, x: Math.max(0, Math.round(x)), y: Math.max(0, Math.round(y)), width: Math.round(width), height: Math.round(height) });
    const [rx, ry, rw, rh] = new Uint32Array(buf.slice(0, 16));
    return { x: rx, y: ry, width: rw, height: rh, jpeg: new Blob([buf.slice(16)], { type: "image/jpeg" }) };
  },
  developSave: (photoId: string, params: DevelopParams, label: string) => invoke<{ version: number; thumbPath: string | null; previewPath: string | null } | null>("develop_save", { photoId, params, label }),
  editHistory: (photoId: string) => invoke<EditRow[]>("edit_history", { photoId }),
  presets: () => invoke<PresetRow[]>("list_presets"),
  createPreset: (name: string, group: string, params: DevelopParams) => invoke<PresetRow>("create_preset", { name, group, params }),
  deletePreset: (id: string) => invoke<void>("delete_preset", { id }),
  importPresets: (paths: string[]) => invoke<PresetImportResult[]>("import_presets", { paths }),
  exportPreset: (id: string, path: string) => invoke<void>("export_preset", { id, path }),
  applyEdit: (photoIds: string[], params: DevelopParams, label: string) => invoke<number>("apply_edit", { photoIds, params, label }),
  exportProfiles: () => invoke<ExportProfile[]>("export_profiles"),
  saveExportProfile: (id: string | null, name: string, settings: ExportSettings) => invoke<string>("save_export_profile", { id, name, settings }),
  deleteExportProfile: (id: string) => invoke<void>("delete_export_profile", { id }),
  exportConfig: () => invoke<ExportConfig>("export_config"),
  setExportConfig: (config: ExportConfig) => invoke<void>("set_export_config", { config }),
  watermarkPreview: async (photoId: string, watermark: WatermarkConfig) =>
    new Blob([await invoke<ArrayBuffer>("watermark_preview", { photoId, watermark })], { type: "image/jpeg" }),
  photoIds: (query: PhotoQuery) => invoke<string[]>("photo_ids", { query }),
  startExport: (profileId: string, photoIds: string[], dest: string, skipUnchanged: boolean) =>
    invoke<string>("start_export", { profileId, photoIds, dest, skipUnchanged }),
  exportJobs: () => invoke<ExportJob[]>("export_jobs"),
  exportJobErrors: (jobId: string) => invoke<[string, string][]>("export_job_errors", { jobId }),
  pauseExport: (jobId: string) => invoke<boolean>("pause_export", { jobId }),
  cancelExport: (jobId: string) => invoke<boolean>("cancel_export", { jobId }),
  resumeExport: (jobId: string) => invoke<void>("resume_export", { jobId }),
  deleteExportJob: (jobId: string) => invoke<void>("delete_export_job", { jobId }),
  photos: (query: PhotoQuery) => invoke<{ total: number; items: PhotoRow[] }>("list_photos", { query }),
  importSessions: () => invoke<ImportSession[]>("list_import_sessions"),
  startImport: (options: ImportOptions) => invoke<void>("start_import", { options }),
  cancelImport: () => invoke<boolean>("cancel_import"),
  verifyFiles: () => invoke<{ checked: number; missing: number }>("verify_files"),
  integrityCheck: () => invoke<string[]>("integrity_check"),
  backup: () => invoke<string>("backup_catalog"),
  hardware: () => invoke<HardwareInfo>("hardware_info"),
  usage: () => invoke<LiveUsage | null>("hardware_usage"),
  rawEngine: () => invoke<{ libraw: string }>("raw_engine_info"),
};

export function errMsg(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : "Erro inesperado";
}
