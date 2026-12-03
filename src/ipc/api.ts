// Rust 커맨드 호출 래퍼. 타입은 crates/tsp-core/src/lib.rs와 맞춘다.
// (tauri-specta 2.0이 정식 출시되면 자동 생성으로 바꾼다: ADR 0001, 로컬 docs/)
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";
import type { Settings } from "../stores/settingsStore";

export type DocId = number;

export interface PageSize {
  width: number;
  height: number;
}

export interface DocInfo {
  id: DocId;
  path: string;
  title: string | null;
  pageCount: number;
  pages: PageSize[];
}

export interface Rect {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

/** 페이지 텍스트. `text`의 n번째 코드 포인트와 `boxes[n]`이 짝이다(0–1 정규화, 왼쪽 위 원점). */
export interface PageText {
  text: string;
  boxes: Rect[];
}

export interface OutlineItem {
  title: string;
  page: number | null;
  children: OutlineItem[];
}

export interface SearchOptions {
  caseSensitive: boolean;
  wholeWord: boolean;
}

export interface Hit {
  start: number;
  end: number;
  rects: Rect[];
  before: string;
  text: string;
  after: string;
}

export interface PageHits {
  searchId: number;
  page: number;
  hits: Hit[];
}

export interface SearchDone {
  searchId: number;
  total: number;
  truncated: boolean;
  cancelled: boolean;
}

// ───────── 주석 (crates/tsp-annot/src/model.rs) ─────────
// 좌표는 화면 비율 공간(0–1, 왼쪽 위 원점). 선 굵기·글자 크기는 pt.

export interface Point {
  x: number;
  y: number;
}

/** 왼쪽 위, 오른쪽 위, 왼쪽 아래, 오른쪽 아래. */
export type Quad = [Point, Point, Point, Point];

export interface Rgb {
  r: number;
  g: number;
  b: number;
}

export type AnnotKind =
  | { type: "highlight"; quads: Quad[] }
  | { type: "underline"; quads: Quad[] }
  | { type: "strikeOut"; quads: Quad[] }
  | { type: "ink"; strokes: Point[][]; width: number }
  | { type: "square"; rect: Rect; width: number; fill: Rgb | null }
  | { type: "circle"; rect: Rect; width: number; fill: Rgb | null }
  | { type: "freeText"; rect: Rect; fontSize: number }
  | { type: "note"; at: Point };

export type AnnotType = AnnotKind["type"];

export type Annotation = AnnotKind & {
  /** 새 주석은 빈 문자열로 보내면 Rust가 만든다. */
  id: string;
  page: number;
  color: Rgb;
  opacity: number;
  contents: string;
  author: string | null;
};

export interface EditState {
  revision: number;
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
  /** 다시 그려야 할 페이지. */
  pages: number[];
  annotations: Annotation[];
  path: string;
  /** 페이지 구성이 바뀌었으면 새 문서 정보. 모든 페이지를 다시 그려야 한다. */
  doc: DocInfo | null;
}

/** 페이지 관리 작업(src-tauri/src/edit.rs의 PageCommand). 페이지 번호는 0부터. */
export type PageCommand =
  | { type: "move"; pages: number[]; to: number }
  | { type: "rotate"; pages: number[]; delta: number }
  | { type: "delete"; pages: number[] }
  | { type: "insertBlank"; at: number; width: number; height: number }
  | { type: "import"; at: number; path: string; password: string | null };

/** 글꼴 특징(시스템 글꼴 고르기용). */
export interface FontStyle {
  name: string;
  bold: boolean;
  italic: boolean;
  serif: boolean;
  mono: boolean;
}

/** 화면 비율 사각형 [x0, y0, x1, y1](왼쪽 위 원점). */
export type ViewRect = [number, number, number, number];

/** 편집할 수 있는 텍스트: 원래 줄(`b{n}`) 또는 새로 넣거나 고친 텍스트. */
export interface TextItem {
  id: string;
  text: string;
  bounds: ViewRect;
  /** 글자 크기(pt). */
  size: number;
  color: [number, number, number];
  font: FontStyle;
  /** 여러 줄 문단 ID(`p{n}`). */
  block: string | null;
  added: boolean;
  multiline: boolean;
}

export interface BlockItem {
  id: string;
  items: string[];
  text: string;
  bounds: ViewRect;
}

export interface ImageItem {
  id: string;
  bounds: ViewRect;
  added: boolean;
}

export interface PageContent {
  page: number;
  editable: boolean;
  texts: TextItem[];
  blocks: BlockItem[];
  images: ImageItem[];
}

export type ImageKind = "png" | "jpeg";
export type PageLayout = "fit" | "a4" | "letter";

export type CompressLevel = "low" | "medium" | "high";

export interface CompressReport {
  original: number;
  compressed: number;
  images: number;
  duplicates: number;
}

/** 인식한 단어(PDF 공간). */
export interface OcrText {
  text: string;
  origin: [number, number];
  dir: [number, number];
  size: number;
  width: number;
}

export interface OcrPage {
  page: number;
  words: OcrText[];
}

/** 한 페이지의 가릴 영역들(화면 비율). */
export interface RedactMark {
  page: number;
  rects: ViewRect[];
}

/** 가리기 결과. `leftover`는 영역 안에 아직 남은 글자 수(0이어야 한다). */
export interface RedactResult {
  state: EditState;
  leftover: number;
}

export interface Security {
  userPassword: string;
  ownerPassword: string;
  allowPrint: boolean;
  allowCopy: boolean;
  allowEdit: boolean;
  allowAnnotate: boolean;
}

/** 저장할 때의 암호 변경. */
export type SecurityChange = { kind: "keep" } | { kind: "remove" } | ({ kind: "set" } & Security);

export interface SecurityInfo {
  encrypted: boolean;
  pending: SecurityChange;
}

/** 워터마크·머리글/바닥글을 넣을 페이지(1부터). */
export type PageFilter =
  | { kind: "all" }
  | { kind: "odd" }
  | { kind: "even" }
  | { kind: "range"; from: number; to: number };

export interface Watermark {
  text: string;
  imagePath: string | null;
  /** pt */
  size: number;
  color: Rgb;
  bold: boolean;
  opacity: number;
  /** 시계 반대 방향(도) */
  rotation: number;
  /** 이미지 폭(페이지 폭 비율) */
  scale: number;
  tiled: boolean;
  behind: boolean;
  pages: PageFilter;
}

/** 칸 순서: 위 왼쪽·가운데·오른쪽, 아래 왼쪽·가운데·오른쪽. {page}·{total}·{date}를 쓸 수 있다. */
export interface HeaderFooter {
  slots: [string, string, string, string, string, string];
  size: number;
  color: Rgb;
  margin: number;
  start: number;
  date: string;
  pages: PageFilter;
}

export interface DecorInfo {
  watermark: Watermark | null;
  headerFooter: HeaderFooter | null;
  /** 파일에 원래 있던 것(이번에 지우지 않았으면). */
  fileWatermark: boolean;
  fileHeaderFooter: boolean;
  /** 파일에 있던 것의 설정(이 앱으로 넣었으면). */
  fileWatermarkSettings: Watermark | null;
  fileHeaderFooterSettings: HeaderFooter | null;
}

/** 양식 필드 종류. */
export type FieldKind =
  | { kind: "text"; multiline: boolean; password: boolean; maxLen: number | null; comb: boolean }
  | { kind: "checkbox" }
  | { kind: "radio" }
  | { kind: "combo"; editable: boolean }
  | { kind: "list"; multi: boolean }
  | { kind: "button" }
  | { kind: "signature" };

/** 필드 값. 체크·라디오는 켜진 상태 이름(꺼짐은 "Off"), 선택은 내보내기 값 목록. */
export type FormValue =
  | { type: "text"; value: string }
  | { type: "choice"; value: string[] }
  | { type: "state"; value: string };

export interface FieldWidget {
  page: number;
  bounds: ViewRect;
  on: string | null;
}

export interface FormField {
  id: string;
  name: string;
  kind: FieldKind;
  value: FormValue;
  readOnly: boolean;
  required: boolean;
  options: { value: string; label: string }[];
  widgets: FieldWidget[];
  /** pt. 0이면 자동. */
  fontSize: number;
  align: number;
}

/** 내용 편집 커맨드. 좌표는 화면 비율 공간. */
export type ContentCommand =
  | { type: "setText"; id: string; text: string }
  | { type: "setBlockText"; id: string; text: string }
  | {
      type: "addText";
      x: number;
      y: number;
      text: string;
      size: number;
      color: [number, number, number];
      width: number | null;
      font: FontStyle | null;
    }
  | { type: "moveText"; id: string; dx: number; dy: number }
  | { type: "deleteText"; id: string }
  | { type: "placeImage"; id: string; bounds: ViewRect }
  | { type: "deleteImage"; id: string }
  | { type: "replaceImage"; id: string; path: string }
  | { type: "insertImage"; path: string; x: number; y: number };

export interface RecoveryInfo {
  path: string;
  savedAt: number;
}

export type AppError =
  | { kind: "Io"; message: string }
  | { kind: "Pdf"; message: string }
  | { kind: "PasswordRequired" }
  | { kind: "WrongPassword" }
  | { kind: "NoSuchDocument" }
  | { kind: "PageOutOfRange"; message: number }
  | { kind: "Engine"; message: string };

export function isAppError(e: unknown): e is AppError {
  return typeof e === "object" && e !== null && "kind" in e;
}

export function describeError(e: unknown): string {
  if (!isAppError(e)) return String(e);
  switch (e.kind) {
    case "PasswordRequired":
      return t("errors.passwordRequired");
    case "WrongPassword":
      return t("errors.wrongPassword");
    case "NoSuchDocument":
      return t("errors.noSuchDocument");
    case "PageOutOfRange":
      return t("errors.pageOutOfRange", { page: e.message + 1 });
    case "Io":
      return t("errors.io", { message: e.message });
    case "Pdf":
      return t("errors.pdf", { message: e.message });
    case "Engine":
      return t("errors.engine", { message: e.message });
  }
}

export const commands = {
  openDocument: (path: string, password?: string) =>
    invoke<DocInfo>("open_document", { path, password: password ?? null }),
  closeDocument: (id: DocId) => invoke<void>("close_document", { id }),
  pageText: (doc: DocId, page: number) => invoke<PageText>("page_text", { doc, page }),
  outline: (doc: DocId) => invoke<OutlineItem[]>("outline", { doc }),
  startSearch: (doc: DocId, pageCount: number, query: string, options: SearchOptions) =>
    invoke<number>("start_search", { doc, pageCount, query, options }),
  cancelSearch: () => invoke<void>("cancel_search"),
  takePendingOpens: () => invoke<string[]>("take_pending_opens"),

  annotations: (doc: DocId) => invoke<EditState>("annotations", { doc }),
  addAnnotation: (doc: DocId, annotation: Annotation) => invoke<EditState>("add_annotation", { doc, annotation }),
  updateAnnotation: (doc: DocId, annotation: Annotation) =>
    invoke<EditState>("update_annotation", { doc, annotation }),
  deleteAnnotation: (doc: DocId, id: string) => invoke<EditState>("delete_annotation", { doc, id }),
  undo: (doc: DocId, redo = false) => invoke<EditState>("undo", { doc, redo }),
  pageCommand: (doc: DocId, command: PageCommand) => invoke<EditState>("page_command", { doc, command }),
  pageContent: (doc: DocId, page: number) => invoke<PageContent>("page_content", { doc, page }),
  contentCommand: (doc: DocId, page: number, command: ContentCommand) =>
    invoke<EditState>("content_command", { doc, page, command }),
  exportPageImage: (doc: DocId, page: number, kind: ImageKind, dpi: number, quality: number, path: string) =>
    invoke<void>("export_page_image", { doc, page, kind, dpi, quality, path }),
  imagesToPdf: (paths: string[], layout: PageLayout, margin: number, path: string) =>
    invoke<void>("images_to_pdf", { paths, layout, margin, path }),
  compressPreview: (doc: DocId, level: CompressLevel) => invoke<CompressReport>("compress_preview", { doc, level }),
  compressSave: (doc: DocId, level: CompressLevel, path: string) =>
    invoke<CompressReport>("compress_save", { doc, level, path }),
  looksScanned: (doc: DocId) => invoke<boolean>("looks_scanned", { doc }),
  scannedPages: (doc: DocId) => invoke<number[]>("scanned_pages", { doc }),
  recognizePage: (doc: DocId, page: number) => invoke<OcrPage>("recognize_page", { doc, page }),
  applyOcr: (doc: DocId, results: OcrPage[]) => invoke<EditState>("apply_ocr", { doc, results }),
  redact: (doc: DocId, page: number, rects: ViewRect[]) => invoke<RedactResult>("redact", { doc, page, rects }),
  printDocument: (doc: DocId) => invoke<boolean>("print_document", { doc }),
  redactMany: (doc: DocId, marks: RedactMark[]) => invoke<RedactResult>("redact_many", { doc, marks }),
  findForRedaction: (doc: DocId, query: string, options: SearchOptions) =>
    invoke<RedactMark[]>("find_for_redaction", { doc, query, options }),
  securityInfo: (doc: DocId) => invoke<SecurityInfo>("security_info", { doc }),
  setSecurity: (doc: DocId, change: SecurityChange) => invoke<EditState>("set_security", { doc, change }),
  decorInfo: (doc: DocId) => invoke<DecorInfo>("decor_info", { doc }),
  setWatermark: (doc: DocId, watermark: Watermark | null) => invoke<EditState>("set_watermark", { doc, watermark }),
  setHeaderFooter: (doc: DocId, headerFooter: HeaderFooter | null) =>
    invoke<EditState>("set_header_footer", { doc, headerFooter }),
  formFields: (doc: DocId) => invoke<FormField[]>("form_fields", { doc }),
  setField: (doc: DocId, id: string, value: FormValue) => invoke<EditState>("set_field", { doc, id, value }),
  extractPages: (doc: DocId, pages: number[], path: string) => invoke<void>("extract_pages", { doc, pages, path }),
  splitDocument: (doc: DocId, groups: number[][], dir: string) =>
    invoke<string[]>("split_document", { doc, groups, dir }),
  save: (doc: DocId, path?: string) => invoke<EditState>("save_document", { doc, path: path ?? null }),
  recoveryInfo: (doc: DocId) => invoke<RecoveryInfo | null>("recovery_info", { doc }),
  restoreRecovery: (doc: DocId) => invoke<EditState>("restore_recovery", { doc }),
  discardRecovery: (doc: DocId) => invoke<void>("discard_recovery", { doc }),
  quitApp: () => invoke<void>("quit_app"),
  getSettings: () => invoke<Settings>("get_settings"),
  setSettings: (settings: Settings) => invoke<Settings>("set_settings", { settings }),
};

// pdfpage:// 프로토콜 주소. macOS는 pdfpage://localhost/, Windows는 http://pdfpage.localhost/.
const PAGE_BASE = convertFileSrc("", "pdfpage");

/** 렌더 폭을 256px 단위로 올려 캐시 적중률을 높인다. */
export function bucketWidth(px: number): number {
  return Math.min(8192, Math.max(256, Math.ceil(px / 256) * 256));
}

/**
 * 페이지 이미지 주소. `background`는 썸네일처럼 급하지 않은 렌더.
 * `rev`는 주석을 바꿀 때마다 올라 WebView 캐시를 깬다(Rust는 무시한다).
 */
export function pageImageUrl(
  doc: DocId,
  page: number,
  widthPx: number,
  background = false,
  rev: number | string = 0,
): string {
  return `${PAGE_BASE}${doc}/${page}?w=${bucketWidth(widthPx)}${background ? "&p=bg" : ""}${rev && rev !== "0.0" ? `&r=${rev}` : ""}`;
}
