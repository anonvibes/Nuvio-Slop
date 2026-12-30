// Seek-bar thumbnails: a picture above the timeline while the pointer rests on it.
// Hover-only on purpose (modest laptops): nothing is asked of Kotlin until the pointer has rested for
// restDelayMs, then only for the place it rests on. No warm-up and no preloading.
// Kotlin (SeekPreviewThumbnailer) answers through window.seekPreviewFrame.
window.createSeekPreview = ({ seek, container, send, formatTime, getState }) => {
  const restDelayMs = 250;
  const maxFrames = 60;
  const thumbWidthPx = 10; // .scrub thumb width in controls.css
  const frames = new Map(); // bucket -> data URL, least recently used first
  let fraction = null; // where the pointer is on the timeline, null when it is not on it
  let restTimer = 0;
  let shown = false;
  let requested = null;
  let unavailable = false;

  const root = document.createElement("div");
  root.className = "seek-preview";
  root.setAttribute("aria-hidden", "true");
  root.hidden = true;
  const frame = root.appendChild(document.createElement("div"));
  frame.className = "seek-preview-frame";
  const image = frame.appendChild(document.createElement("img"));
  image.alt = "";
  const spinner = frame.appendChild(document.createElement("span"));
  spinner.className = "seek-preview-spinner";
  const time = root.appendChild(document.createElement("div"));
  time.className = "seek-preview-time";
  container.appendChild(root);

  const durationMs = () => Math.max(0, Number(getState().durationMs) || 0);
  const enabled = () => {
    const state = getState();
    return Boolean(state.seekPreviewThumbnails) && !unavailable && durationMs() > 0 &&
      Boolean(state.controlsVisible) && !state.isLocked && !state.isInPip;
  };
  // Nearby positions share one picture: a thousandth of the title, between 1 and 5 seconds.
  const bucketFor = (positionMs, duration) => {
    const size = Math.min(5000, Math.max(1000, Math.floor(duration / 1000)));
    return Math.min(Math.floor(duration), Math.floor((positionMs + size / 2) / size) * size);
  };
  const nearest = bucket => {
    let best = "";
    let distance = 10001; // further off is a different scene
    frames.forEach((src, key) => {
      if (Math.abs(key - bucket) < distance) {
        best = src;
        distance = Math.abs(key - bucket);
      }
    });
    return best;
  };

  const render = () => {
    const duration = durationMs();
    const positionMs = Math.round(duration * fraction);
    const bucket = bucketFor(positionMs, duration);
    const exact = frames.get(bucket);
    if (exact) {
      frames.delete(bucket);
      frames.set(bucket, exact);
    }
    const src = exact || nearest(bucket);
    if ((image.getAttribute("src") || "") !== src) {
      if (src) image.setAttribute("src", src);
      else image.removeAttribute("src");
    }
    image.hidden = !src;
    spinner.hidden = Boolean(src);
    time.textContent = formatTime(positionMs);
    root.hidden = false;
    const width = seek.clientWidth;
    const bubbleWidth = root.offsetWidth;
    const center = thumbWidthPx / 2 + fraction * Math.max(0, width - thumbWidthPx);
    const left = Math.max(0, Math.min(width - bubbleWidth, center - bubbleWidth / 2));
    root.style.left = `${seek.offsetLeft + left}px`;
    root.style.top = `${seek.offsetTop}px`;
  };

  const hide = () => {
    window.clearTimeout(restTimer);
    restTimer = 0;
    fraction = null;
    shown = false;
    root.hidden = true;
    if (requested === null) return;
    // Tells Kotlin the picture is no longer wanted.
    requested = null;
    send("seekPreviewEnd", 0);
  };

  const rest = () => {
    restTimer = 0;
    if (fraction === null || !enabled()) return hide();
    shown = true;
    render();
    const duration = durationMs();
    const bucket = bucketFor(Math.round(duration * fraction), duration);
    if (frames.has(bucket) || requested === bucket) return;
    requested = bucket;
    send("seekPreviewRequest", bucket);
  };

  const move = event => {
    if (!enabled()) return hide();
    const rect = seek.getBoundingClientRect();
    const track = rect.width - thumbWidthPx;
    if (track <= 0) return;
    fraction = Math.max(0, Math.min(1, (event.clientX - rect.left - thumbWidthPx / 2) / track));
    if (shown) render();
    window.clearTimeout(restTimer);
    restTimer = window.setTimeout(rest, restDelayMs);
  };

  seek.addEventListener("pointermove", move);
  seek.addEventListener("pointerleave", hide);
  seek.addEventListener("pointercancel", hide);

  window.seekPreviewFrame = answer => {
    const bucket = Number(answer && answer.bucketMs);
    if (!Number.isFinite(bucket) || typeof answer.src !== "string" || !answer.src.startsWith("data:image/")) return;
    frames.delete(bucket);
    frames.set(bucket, answer.src);
    while (frames.size > maxFrames) frames.delete(frames.keys().next().value);
    if (requested === bucket) requested = null;
    if (shown) render();
  };
  window.seekPreviewUnavailable = () => {
    unavailable = true;
    hide();
  };

  // Called after each chrome render: hiding the controls or switching the setting off closes the picture.
  return { sync: () => { if (fraction !== null && !enabled()) hide(); } };
};
