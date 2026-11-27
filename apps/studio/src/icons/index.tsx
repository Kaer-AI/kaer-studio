/**
 * Kaer icon set: one {@link Icon} component plus a named component per glyph
 * (`<IconPen />` is `<Icon name="pen" />`).
 */
import { Icon, type IconProps } from "./Icon";
import type { IconName } from "./glyphs";

export { Icon, KaerMark, type IconProps, type KaerMarkProps } from "./Icon";
export { GLYPHS, ICON_NAMES, type IconName } from "./glyphs";

/** Props of the named icon components (everything but `name`). */
export type NamedIconProps = Omit<IconProps, "name">;

function named(name: IconName) {
  const C = (props: NamedIconProps) => <Icon name={name} {...props} />;
  C.displayName = `Icon(${name})`;
  return C;
}

/** Icon "kaer". */
export const IconKaer = named("kaer");
/** Icon "studio". */
export const IconStudio = named("studio");
/** Icon "board". */
export const IconBoard = named("board");
/** Icon "library". */
export const IconLibrary = named("library");
/** Icon "agents". */
export const IconAgents = named("agents");
/** Icon "skills". */
export const IconSkills = named("skills");
/** Icon "connections". */
export const IconConnections = named("connections");
/** Icon "renders". */
export const IconRenders = named("renders");
/** Icon "settings". */
export const IconSettings = named("settings");
/** Icon "select". */
export const IconSelect = named("select");
/** Icon "hand". */
export const IconHand = named("hand");
/** Icon "pen". */
export const IconPen = named("pen");
/** Icon "rect". */
export const IconRect = named("rect");
/** Icon "ellipse". */
export const IconEllipse = named("ellipse");
/** Icon "ink". */
export const IconInk = named("ink");
/** Icon "brush". */
export const IconBrush = named("brush");
/** Icon "eraser". */
export const IconEraser = named("eraser");
/** Icon "bucket". */
export const IconBucket = named("bucket");
/** Icon "text". */
export const IconText = named("text");
/** Icon "eyedropper". */
export const IconEyedropper = named("eyedropper");
/** Icon "zoom". */
export const IconZoom = named("zoom");
/** Icon "eye". */
export const IconEye = named("eye");
/** Icon "eye-off". */
export const IconEyeOff = named("eye-off");
/** Icon "lock". */
export const IconLock = named("lock");
/** Icon "unlock". */
export const IconUnlock = named("unlock");
/** Icon "group". */
export const IconGroup = named("group");
/** Icon "path". */
export const IconPath = named("path");
/** Icon "image". */
export const IconImage = named("image");
/** Icon "paint-layer". */
export const IconPaintLayer = named("paint-layer");
/** Icon "plus". */
export const IconPlus = named("plus");
/** Icon "minus". */
export const IconMinus = named("minus");
/** Icon "close". */
export const IconClose = named("close");
/** Icon "check". */
export const IconCheck = named("check");
/** Icon "chevron-down". */
export const IconChevronDown = named("chevron-down");
/** Icon "chevron-up". */
export const IconChevronUp = named("chevron-up");
/** Icon "chevron-left". */
export const IconChevronLeft = named("chevron-left");
/** Icon "chevron-right". */
export const IconChevronRight = named("chevron-right");
/** Icon "play". */
export const IconPlay = named("play");
/** Icon "pause". */
export const IconPause = named("pause");
/** Icon "step-back". */
export const IconStepBack = named("step-back");
/** Icon "step-forward". */
export const IconStepForward = named("step-forward");
/** Icon "loop". */
export const IconLoop = named("loop");
/** Icon "onion". */
export const IconOnion = named("onion");
/** Icon "keyframe". */
export const IconKeyframe = named("keyframe");
/** Icon "undo". */
export const IconUndo = named("undo");
/** Icon "redo". */
export const IconRedo = named("redo");
/** Icon "history". */
export const IconHistory = named("history");
/** Icon "search". */
export const IconSearch = named("search");
/** Icon "copy". */
export const IconCopy = named("copy");
/** Icon "trash". */
export const IconTrash = named("trash");
/** Icon "folder". */
export const IconFolder = named("folder");
/** Icon "upload". */
export const IconUpload = named("upload");
/** Icon "download". */
export const IconDownload = named("download");
/** Icon "export". */
export const IconExport = named("export");
/** Icon "external". */
export const IconExternal = named("external");
/** Icon "link". */
export const IconLink = named("link");
/** Icon "film". */
export const IconFilm = named("film");
/** Icon "camera". */
export const IconCamera = named("camera");
/** Icon "music". */
export const IconMusic = named("music");
/** Icon "volume". */
export const IconVolume = named("volume");
/** Icon "volume-off". */
export const IconVolumeOff = named("volume-off");
/** Icon "sparkle". */
export const IconSparkle = named("sparkle");
/** Icon "wand". */
export const IconWand = named("wand");
/** Icon "plug". */
export const IconPlug = named("plug");
/** Icon "terminal". */
export const IconTerminal = named("terminal");
/** Icon "key". */
export const IconKey = named("key");
/** Icon "sun". */
export const IconSun = named("sun");
/** Icon "moon". */
export const IconMoon = named("moon");
/** Icon "monitor". */
export const IconMonitor = named("monitor");
/** Icon "grid". */
export const IconGrid = named("grid");
/** Icon "more". */
export const IconMore = named("more");
/** Icon "drag-handle". */
export const IconDragHandle = named("drag-handle");
/** Icon "refresh". */
export const IconRefresh = named("refresh");
/** Icon "send". */
export const IconSend = named("send");
/** Icon "stop". */
export const IconStop = named("stop");
/** Icon "warning". */
export const IconWarning = named("warning");
/** Icon "info". */
export const IconInfo = named("info");
/** Icon "review". */
export const IconReview = named("review");
/** Icon "comment". */
export const IconComment = named("comment");
/** Icon "layers". */
export const IconLayers = named("layers");
/** Icon "palette". */
export const IconPalette = named("palette");
