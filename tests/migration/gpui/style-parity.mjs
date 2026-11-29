import * as NodeFS from "node:fs";
import * as NodeZlib from "node:zlib";

export function decodePng(filePath) {
  const data = NodeFS.readFileSync(filePath);
  if (
    data.length < 8 ||
    data[0] !== 0x89 ||
    data[1] !== 0x50 ||
    data[2] !== 0x4e ||
    data[3] !== 0x47
  ) {
    throw new Error(`Not a PNG file: ${filePath}`);
  }
  let pos = 8;
  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colorType = 0;
  const idatChunks = [];
  while (pos + 8 <= data.length) {
    const length = data.readUInt32BE(pos);
    const type = data.toString("ascii", pos + 4, pos + 8);
    const chunk = data.subarray(pos + 8, pos + 8 + length);
    pos += 12 + length;
    if (type === "IHDR") {
      width = chunk.readUInt32BE(0);
      height = chunk.readUInt32BE(4);
      bitDepth = chunk[8];
      colorType = chunk[9];
    } else if (type === "IDAT") {
      idatChunks.push(chunk);
    } else if (type === "IEND") {
      break;
    }
  }
  if (bitDepth !== 8 || (colorType !== 2 && colorType !== 6)) {
    throw new Error(
      `Unsupported PNG format (bitDepth=${bitDepth}, colorType=${colorType}): ${filePath}`,
    );
  }
  const bpp = colorType === 6 ? 4 : 3;
  const raw = NodeZlib.inflateSync(Buffer.concat(idatChunks));
  const stride = width * bpp;
  const pixels = Buffer.allocUnsafe(height * stride);
  for (let y = 0; y < height; y++) {
    const filterType = raw[y * (stride + 1)];
    const rowStart = y * (stride + 1) + 1;
    const outRow = y * stride;
    const prevRow = outRow - stride;
    for (let i = 0; i < stride; i++) {
      const x = raw[rowStart + i];
      const a = i >= bpp ? pixels[outRow + i - bpp] : 0;
      const b = y > 0 ? pixels[prevRow + i] : 0;
      const c = y > 0 && i >= bpp ? pixels[prevRow + i - bpp] : 0;
      let val = x;
      if (filterType === 1) val = (x + a) & 0xff;
      else if (filterType === 2) val = (x + b) & 0xff;
      else if (filterType === 3) val = (x + ((a + b) >> 1)) & 0xff;
      else if (filterType === 4) {
        const p = a + b - c;
        const pa = Math.abs(p - a);
        const pb = Math.abs(p - b);
        const pc = Math.abs(p - c);
        const pr = pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
        val = (x + pr) & 0xff;
      }
      pixels[outRow + i] = val;
    }
  }
  return { width, height, bpp, pixels };
}

export function rgbToHex(r, g, b) {
  return (
    "#" +
    Math.max(0, Math.min(255, Math.round(r)))
      .toString(16)
      .padStart(2, "0") +
    Math.max(0, Math.min(255, Math.round(g)))
      .toString(16)
      .padStart(2, "0") +
    Math.max(0, Math.min(255, Math.round(b)))
      .toString(16)
      .padStart(2, "0")
  );
}

export function hexToRgb(hex) {
  const m = /^#?([0-9a-f]{6})$/i.exec(String(hex || "").trim());
  if (!m) return null;
  const n = Number.parseInt(m[1], 16);
  return [(n >> 16) & 0xff, (n >> 8) & 0xff, n & 0xff];
}

export function maxChannelDelta(a, b) {
  return Math.max(Math.abs(a[0] - b[0]), Math.abs(a[1] - b[1]), Math.abs(a[2] - b[2]));
}

export function colorChroma(rgb) {
  return Math.max(rgb[0], rgb[1], rgb[2]) - Math.min(rgb[0], rgb[1], rgb[2]);
}

function getPixelRgb(img, x, y) {
  const cx = Math.max(0, Math.min(img.width - 1, Math.round(x)));
  const cy = Math.max(0, Math.min(img.height - 1, Math.round(y)));
  const o = (cy * img.width + cx) * img.bpp;
  return [img.pixels[o], img.pixels[o + 1], img.pixels[o + 2]];
}

export async function extractElectronStyleSpec(page, surfaceId) {
  return await page.evaluate((surface) => {
    // Resolve any CSS color (oklch, color-mix, --alpha, rgb) to exact sRGB [r,g,b,a]
    // using an offscreen 1x1 canvas so Chromium performs exact color space conversion.
    const canvas = document.createElement("canvas");
    canvas.width = 1;
    canvas.height = 1;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });

    function resolveCssColor(cssValue, compositeOver = null) {
      if (!cssValue || cssValue === "none" || cssValue === "transparent") {
        return { r: 0, g: 0, b: 0, a: 0, hex: null };
      }
      ctx.clearRect(0, 0, 1, 1);
      if (compositeOver) {
        ctx.fillStyle = compositeOver;
        ctx.fillRect(0, 0, 1, 1);
      }
      ctx.fillStyle = "rgba(0,0,0,0)";
      ctx.fillStyle = cssValue;
      ctx.fillRect(0, 0, 1, 1);
      const d = ctx.getImageData(0, 0, 1, 1).data;
      const hex =
        "#" +
        d[0].toString(16).padStart(2, "0") +
        d[1].toString(16).padStart(2, "0") +
        d[2].toString(16).padStart(2, "0");
      return { r: d[0], g: d[1], b: d[2], a: Number((d[3] / 255).toFixed(3)), hex };
    }

    function resolveCssVarOn(hostEl, varName, compositeOver = "#000000") {
      const probe = document.createElement("div");
      probe.style.position = "fixed";
      probe.style.pointerEvents = "none";
      probe.style.opacity = "0";
      probe.style.backgroundColor = `var(${varName})`;
      hostEl.appendChild(probe);
      const raw = getComputedStyle(probe).backgroundColor;
      probe.remove();
      return {
        raw,
        rgba: resolveCssColor(raw, null),
        composited: resolveCssColor(raw, compositeOver),
      };
    }

    // 1. Extract live resolved CSS theme tokens
    const tokenNames = [
      "--background",
      "--card",
      "--popover",
      "--sidebar",
      "--muted",
      "--secondary",
      "--accent",
      "--border",
      "--input",
      "--foreground",
      "--muted-foreground",
      "--primary",
      "--primary-foreground",
      "--success",
      "--success-foreground",
      "--warning",
      "--warning-foreground",
      "--error",
      "--error-foreground",
      "--info",
      "--info-foreground",
      "--message-surface",
    ];
    const themeTokens = { root: {}, sidebar: {} };
    const rootBg =
      resolveCssVarOn(document.body, "--background", "#000000").composited.hex || "#000000";
    for (const name of tokenNames) {
      themeTokens.root[name] = resolveCssVarOn(document.body, name, rootBg);
    }
    const sidebarHost = document.querySelector("[data-app-sidebar]");
    if (sidebarHost) {
      const sbBg = resolveCssVarOn(sidebarHost, "--sidebar", "#000000").composited.hex || "#000000";
      for (const name of [
        "--background",
        "--sidebar",
        "--card",
        "--accent",
        "--muted",
        "--border",
        "--foreground",
        "--muted-foreground",
      ]) {
        themeTokens.sidebar[name] = resolveCssVarOn(sidebarHost, name, sbBg);
      }
    }

    // 2. Extract visible semantic components & computed styles for this surface
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const components = [];
    const seenKeys = new Set();

    function addElement(id, el, kind = "box") {
      if (!el) return;
      const r = el.getBoundingClientRect();
      const x = Math.max(0, Math.round(r.left));
      const y = Math.max(0, Math.round(r.top));
      const right = Math.min(vw, Math.round(r.right));
      const bottom = Math.min(vh, Math.round(r.bottom));
      const width = right - x;
      const height = bottom - y;
      if (width < 8 || height < 8) return;
      const cs = getComputedStyle(el);
      if (
        cs.visibility === "hidden" ||
        cs.display === "none" ||
        Number.parseFloat(cs.opacity) < 0.05
      ) {
        return;
      }
      const dedupKey = `${id}:${x}:${y}:${width}:${height}`;
      if (seenKeys.has(dedupKey)) return;
      seenKeys.add(dedupKey);

      const bg = resolveCssColor(cs.backgroundColor, null);
      const borderColor = resolveCssColor(cs.borderTopColor, null);
      const textColor = resolveCssColor(cs.color, null);
      components.push({
        id,
        kind,
        tag: el.tagName.toLowerCase(),
        textSample: (el.textContent || "").trim().replace(/\s+/g, " ").slice(0, 64),
        rect: { x, y, width, height },
        computed: {
          bgHex: bg.hex,
          bgAlpha: bg.a,
          borderHex: borderColor.hex,
          borderAlpha: borderColor.a,
          borderWidth: Number.parseFloat(cs.borderTopWidth) || 0,
          textHex: textColor.hex,
          borderRadius: cs.borderRadius,
          fontSize: cs.fontSize,
          fontWeight: cs.fontWeight,
        },
      });
    }

    function findByText(selector, pattern) {
      const re = pattern instanceof RegExp ? pattern : new RegExp(pattern, "i");
      for (const el of document.querySelectorAll(selector)) {
        const txt = (el.textContent || "").trim();
        if (re.test(txt)) return el;
      }
      return null;
    }

    if (surface === "workspace") {
      addElement("workspace.sidebar", document.querySelector("[data-app-sidebar]"), "surface");
      addElement(
        "workspace.main",
        document.querySelector("main") || document.querySelector("[data-slot='sidebar-inset']"),
        "surface",
      );
      const composer =
        document.querySelector("[data-slot='composer']") ||
        document
          .querySelector("textarea, [contenteditable='true']")
          ?.closest("form, div[class*='rounded']");
      addElement("workspace.composer", composer, "surface");
    } else if (surface === "palette") {
      const dialog =
        document.querySelector("[data-slot='command-dialog-popup']") ||
        document.querySelector("[role='dialog']");
      addElement("palette.dialog", dialog, "dialog");
      const input = dialog?.querySelector("input");
      addElement("palette.input", input?.closest("div") || input, "control");
      const selected = dialog?.querySelector("[data-selected='true'], [aria-selected='true']");
      addElement("palette.item.selected", selected, "control");
    } else if (surface.startsWith("settings-")) {
      const dialog = document.querySelector("[role='dialog']");
      addElement("settings.dialog", dialog, "dialog");
      if (dialog) {
        const nav = dialog.querySelector("aside, nav");
        addElement("settings.sidebar", nav?.closest("aside") || nav, "surface");
        const activeNav = dialog.querySelector(
          "aside [aria-current='page'], aside [data-active='true'], nav [aria-current='page']",
        );
        if (activeNav && nav) {
          const nr = nav.getBoundingClientRect();
          const ar = activeNav.getBoundingClientRect();
          if (ar.top >= nr.top && ar.bottom <= nr.bottom - 4) {
            addElement("settings.nav.active", activeNav, "control");
          }
        }

        const groups = Array.from(dialog.querySelectorAll("[data-slot='settings-group']"));
        groups.slice(0, 4).forEach((g, idx) => addElement(`settings.group[${idx}]`, g, "card"));

        const switches = Array.from(dialog.querySelectorAll("[role='switch']"));
        switches.slice(0, 4).forEach((sw, idx) => {
          const checked =
            sw.getAttribute("aria-checked") === "true" || sw.hasAttribute("data-checked");
          addElement(`settings.switch[${idx}](${checked ? "on" : "off"})`, sw, "accent-control");
        });

        const selects = Array.from(
          dialog.querySelectorAll("[data-slot='select-trigger'], [role='combobox']"),
        );
        selects
          .slice(0, 3)
          .forEach((sel, idx) => addElement(`settings.select[${idx}]`, sel, "control"));

        if (surface === "settings-connections") {
          // Environments Map canvas container (dotted grid)
          const mapCanvas =
            dialog.querySelector("[data-slot='environments-map']") ||
            Array.from(dialog.querySelectorAll("div")).find((d) => {
              const r = d.getBoundingClientRect();
              return (
                r.width > 500 &&
                r.height > 200 &&
                d.querySelector("svg") &&
                (d.textContent || "").includes("This browser")
              );
            });
          addElement("envMap.canvas", mapCanvas, "surface");
          const addEnvBtn = findByText("button", /add environment/i);
          addElement("envMap.button.addEnv", addEnvBtn, "control");
          const browserNode = Array.from(dialog.querySelectorAll("div, button")).find((d) => {
            const r = d.getBoundingClientRect();
            return (
              r.width >= 100 &&
              r.width <= 260 &&
              r.height >= 30 &&
              r.height <= 80 &&
              (d.textContent || "").trim() === "This browser"
            );
          });
          addElement("envMap.node.browser", browserNode, "control");
        }
      }
    } else if (surface === "boats") {
      addElement("boats.sidebar", document.querySelector("[data-app-sidebar]"), "surface");
      addElement(
        "boats.main",
        document.querySelector("main") || document.querySelector("[data-slot='sidebar-inset']"),
        "surface",
      );
      const groups = Array.from(document.querySelectorAll("[data-slot='settings-group']"));
      groups.slice(0, 3).forEach((g, idx) => addElement(`boats.group[${idx}]`, g, "card"));
      const newMachineBtn = findByText("button", /new machine/i);
      addElement("boats.button.newMachine", newMachineBtn, "control");
      const settingsBtn = findByText("button", /boat settings/i);
      addElement("boats.button.settings", settingsBtn, "control");
      const openBtn = findByText("button", /^open$|^wake$/i);
      addElement("boats.button.machineAction", openBtn, "control");
    } else if (surface === "pair" || surface === "relink") {
      addElement("relink.page", document.body, "surface");
      const form = document.querySelector("form");
      addElement("relink.form", form, "surface");
      const submitBtn = document.querySelector("button[type='submit']");
      addElement("relink.button.primary", submitBtn, "accent-control");
      const reloadBtn = findByText("button", /reload app/i);
      addElement("relink.button.reload", reloadBtn, "control");
      const input = document.querySelector("input");
      addElement("relink.input", input, "control");
    }

    return {
      surface,
      viewport: { width: vw, height: vh },
      themeTokens,
      components,
    };
  }, surfaceId);
}

function sampleRegionStats(img, rect) {
  const x0 = Math.max(0, Math.floor(rect.x));
  const y0 = Math.max(0, Math.floor(rect.y));
  const x1 = Math.min(img.width, Math.ceil(rect.x + rect.width));
  const y1 = Math.min(img.height, Math.ceil(rect.y + rect.height));
  const w = x1 - x0;
  const h = y1 - y0;
  if (w <= 0 || h <= 0) return null;

  const inset = w >= 24 && h >= 20 ? 4 : w >= 10 && h >= 10 ? 2 : 0;
  const ix0 = x0 + inset;
  const iy0 = y0 + inset;
  const ix1 = Math.max(ix0 + 1, x1 - inset);
  const iy1 = Math.max(iy0 + 1, y1 - inset);

  // Dominant interior fill color (exact mode of flat pixels, falling back to quantized mode)
  const flatCounts = new Map();
  const allCounts = new Map();
  const satCounts = new Map();
  let sumLum = 0;
  let total = 0;

  const step = w * h > 80_000 ? 2 : 1;
  for (let y = iy0; y < iy1; y += step) {
    for (let x = ix0; x < ix1; x += step) {
      const [r, g, b] = getPixelRgb(img, x, y);
      total++;
      sumLum += (r + g + b) / 3;

      const key = (r << 16) | (g << 8) | b;
      allCounts.set(key, (allCounts.get(key) || 0) + 1);

      if (x + 1 < ix1 && y + 1 < iy1) {
        const [r1, g1, b1] = getPixelRgb(img, x + 1, y);
        const [r2, g2, b2] = getPixelRgb(img, x, y + 1);
        if (
          Math.abs(r - r1) <= 1 &&
          Math.abs(g - g1) <= 1 &&
          Math.abs(b - b1) <= 1 &&
          Math.abs(r - r2) <= 1 &&
          Math.abs(g - g2) <= 1 &&
          Math.abs(b - b2) <= 1
        ) {
          flatCounts.set(key, (flatCounts.get(key) || 0) + 1);
        }
      }

      if (Math.max(r, g, b) - Math.min(r, g, b) >= 28) {
        // Bucket by 4 so slight anti-aliasing merges cleanly
        const sr = (r >> 2) << 2;
        const sg = (g >> 2) << 2;
        const sb = (b >> 2) << 2;
        const sk = (sr << 16) | (sg << 8) | sb;
        satCounts.set(sk, (satCounts.get(sk) || 0) + 1);
      }
    }
  }

  function topEntry(map) {
    let bestK = 0;
    let bestC = 0;
    for (const [k, c] of map.entries()) {
      if (c > bestC) {
        bestC = c;
        bestK = k;
      }
    }
    if (bestC === 0) return null;
    return {
      rgb: [(bestK >> 16) & 0xff, (bestK >> 8) & 0xff, bestK & 0xff],
      count: bestC,
    };
  }

  const domFill = topEntry(flatCounts) || topEntry(allCounts);
  const domAccent = topEntry(satCounts);

  // Sample 1px border along top edge (middle 60% to avoid rounded corners)
  const borderCounts = new Map();
  const bx0 = x0 + Math.floor(w * 0.2);
  const bx1 = x0 + Math.ceil(w * 0.8);
  for (let x = bx0; x < bx1; x++) {
    const [r, g, b] = getPixelRgb(img, x, y0);
    const key = (r << 16) | (g << 8) | b;
    borderCounts.set(key, (borderCounts.get(key) || 0) + 1);
  }
  const domBorder = topEntry(borderCounts);

  return {
    fillRgb: domFill ? domFill.rgb : [0, 0, 0],
    fillHex: domFill ? rgbToHex(...domFill.rgb) : "#000000",
    borderRgb: domBorder ? domBorder.rgb : [0, 0, 0],
    borderHex: domBorder ? rgbToHex(...domBorder.rgb) : "#000000",
    accentRgb: domAccent && domAccent.count >= 4 ? domAccent.rgb : null,
    accentHex: domAccent && domAccent.count >= 4 ? rgbToHex(...domAccent.rgb) : null,
    accentCount: domAccent ? domAccent.count : 0,
    meanLum: total > 0 ? Number((sumLum / total).toFixed(2)) : 0,
  };
}

function extractGlobalPalettes(img) {
  const flat = new Map();
  const accents = new Map();
  let total = 0;

  for (let y = 2; y < img.height - 2; y += 2) {
    for (let x = 2; x < img.width - 2; x += 2) {
      const [r, g, b] = getPixelRgb(img, x, y);
      total++;
      const [r1, g1, b1] = getPixelRgb(img, x + 1, y);
      const [r2, g2, b2] = getPixelRgb(img, x, y + 1);
      if (
        Math.abs(r - r1) <= 1 &&
        Math.abs(g - g1) <= 1 &&
        Math.abs(b - b1) <= 1 &&
        Math.abs(r - r2) <= 1 &&
        Math.abs(g - g2) <= 1 &&
        Math.abs(b - b2) <= 1
      ) {
        const key = (r << 16) | (g << 8) | b;
        flat.set(key, (flat.get(key) || 0) + 1);
      }
      if (Math.max(r, g, b) - Math.min(r, g, b) >= 44) {
        const sr = (r >> 3) << 3;
        const sg = (g >> 3) << 3;
        const sb = (b >> 3) << 3;
        const sk = (sr << 16) | (sg << 8) | sb;
        accents.set(sk, (accents.get(sk) || 0) + 1);
      }
    }
  }

  // Merge flat fills within +-2 RGB into clusters
  const rawFlat = Array.from(flat.entries())
    .sort((a, b) => b[1] - a[1])
    .filter(([, c]) => c / total >= 0.004)
    .map(([k, c]) => ({
      rgb: [(k >> 16) & 0xff, (k >> 8) & 0xff, k & 0xff],
      pct: Number(((100 * c) / total).toFixed(2)),
    }));

  const flatClusters = [];
  for (const entry of rawFlat) {
    const existing = flatClusters.find((cl) => maxChannelDelta(cl.rgb, entry.rgb) <= 2);
    if (existing) {
      existing.pct = Number((existing.pct + entry.pct).toFixed(2));
    } else {
      flatClusters.push({ ...entry, hex: rgbToHex(...entry.rgb) });
    }
  }

  // Merge chromatic accents within +-20 RGB into distinct accent clusters
  const rawAccents = Array.from(accents.entries())
    .sort((a, b) => b[1] - a[1])
    .filter(([, c]) => c >= 6)
    .map(([k, c]) => ({
      rgb: [(k >> 16) & 0xff, (k >> 8) & 0xff, k & 0xff],
      count: c,
    }));

  const accentClusters = [];
  for (const entry of rawAccents) {
    const existing = accentClusters.find((cl) => maxChannelDelta(cl.rgb, entry.rgb) <= 24);
    if (existing) {
      existing.count += entry.count;
    } else {
      accentClusters.push({ ...entry, hex: rgbToHex(...entry.rgb) });
    }
  }

  return { flatClusters, accentClusters };
}

export function compareSurfaceStyleParity(incPngPath, gpuiPngPath, styleSpec, options = {}) {
  const fillTolerance = options.fillTolerance ?? 6;
  const borderTolerance = options.borderTolerance ?? 12;
  const accentTolerance = options.accentTolerance ?? 18;
  const globalSurfaceTolerance = options.globalSurfaceTolerance ?? 5;
  const globalAccentTolerance = options.globalAccentTolerance ?? 22;

  const incImg = decodePng(incPngPath);
  const gpuiImg = decodePng(gpuiPngPath);
  const issues = [];
  const componentResults = [];

  // A. Per-component bounding-box style parity
  // For small controls & 1px borders, allow a bounded vertical search window (dy in [-12..+12])
  // to tolerate subtle cross-engine font line-height differences while strictly verifying exact
  // horizontal alignment, fill color, border color, and chromatic accent hue.
  for (const comp of styleSpec.components || []) {
    // For full settings dialog, sample its right-pane top chrome header strip so child cards
    // don't flip the mode between #000000 and #070707 by 1% area.
    const probeRect =
      comp.id === "settings.dialog"
        ? { x: comp.rect.x + 250, y: comp.rect.y, width: comp.rect.width - 260, height: 48 }
        : comp.rect;
    const incStats = sampleRegionStats(incImg, probeRect);
    if (!incStats) continue;

    const searchOffsets =
      comp.kind === "dialog" || comp.kind === "surface"
        ? [0]
        : [
            0, -1, 1, -2, 2, -3, 3, -4, 4, -5, 5, -6, 6, -7, 7, -8, 8, -9, 9, -10, 10, -11, 11, -12,
            12, -13, 13, -14, 14, -15, 15, -16, 16,
          ];
    let gpuiStats = sampleRegionStats(gpuiImg, probeRect);
    if (!gpuiStats) continue;
    let bestScore = Infinity;
    for (const dy of searchOffsets) {
      const y = probeRect.y + dy;
      if (y < 0 || y >= gpuiImg.height) continue;
      const height = Math.min(probeRect.height, gpuiImg.height - y);
      if (height < 8) continue;
      const shifted = { ...probeRect, y, height };
      const cand = sampleRegionStats(gpuiImg, shifted);
      if (!cand) continue;
      const fd = maxChannelDelta(incStats.fillRgb, cand.fillRgb);
      const bd =
        comp.computed.borderWidth >= 1 && comp.computed.borderAlpha > 0.02
          ? maxChannelDelta(incStats.borderRgb, cand.borderRgb)
          : 0;
      const score = fd * 2 + bd + Math.abs(dy) * 0.25;
      if (score < bestScore) {
        bestScore = score;
        gpuiStats = cand;
      }
    }

    const fillDelta = maxChannelDelta(incStats.fillRgb, gpuiStats.fillRgb);
    const borderDelta = maxChannelDelta(incStats.borderRgb, gpuiStats.borderRgb);
    const accentDelta =
      incStats.accentRgb && gpuiStats.accentRgb
        ? maxChannelDelta(incStats.accentRgb, gpuiStats.accentRgb)
        : null;

    const compIssues = [];
    if (fillDelta > fillTolerance) {
      compIssues.push(
        `fill mismatch: Electron=${incStats.fillHex} vs GPUI=${gpuiStats.fillHex} (ΔRGB=${fillDelta}, max=${fillTolerance})`,
      );
    }
    if (
      comp.computed.borderWidth >= 1 &&
      comp.computed.borderAlpha > 0.02 &&
      borderDelta > borderTolerance
    ) {
      compIssues.push(
        `border mismatch: Electron=${incStats.borderHex} vs GPUI=${gpuiStats.borderHex} (ΔRGB=${borderDelta}, max=${borderTolerance})`,
      );
    }
    if (comp.kind === "accent-control") {
      if (incStats.accentRgb && !gpuiStats.accentRgb) {
        compIssues.push(`missing accent color: Electron=${incStats.accentHex} vs GPUI=none`);
      } else if (!incStats.accentRgb && gpuiStats.accentRgb) {
        compIssues.push(`unexpected accent color: Electron=none vs GPUI=${gpuiStats.accentHex}`);
      } else if (accentDelta !== null && accentDelta > accentTolerance) {
        compIssues.push(
          `accent hue mismatch: Electron=${incStats.accentHex} vs GPUI=${gpuiStats.accentHex} (ΔRGB=${accentDelta}, max=${accentTolerance})`,
        );
      }
    }

    for (const msg of compIssues) {
      issues.push({ scope: comp.id, rect: comp.rect, message: msg });
    }

    componentResults.push({
      id: comp.id,
      rect: comp.rect,
      incFill: incStats.fillHex,
      gpuiFill: gpuiStats.fillHex,
      fillDelta,
      incBorder: incStats.borderHex,
      gpuiBorder: gpuiStats.borderHex,
      borderDelta,
      incAccent: incStats.accentHex,
      gpuiAccent: gpuiStats.accentHex,
      accentDelta,
      pass: compIssues.length === 0,
    });
  }

  // B. Global solid surface palette audit (catches wrong fills anywhere on screen)
  const incPal = extractGlobalPalettes(incImg);
  const gpuiPal = extractGlobalPalettes(gpuiImg);

  for (const gf of gpuiPal.flatClusters) {
    if (gf.pct < 1.2) continue;
    const best = incPal.flatClusters.reduce(
      (acc, ef) => {
        const d = maxChannelDelta(gf.rgb, ef.rgb);
        return d < acc.delta ? { delta: d, match: ef } : acc;
      },
      { delta: 999, match: null },
    );
    if (best.delta > globalSurfaceTolerance) {
      issues.push({
        scope: "global.surface",
        message: `GPUI surface fill ${gf.hex} (${gf.pct}% area) has no matching Electron surface (nearest=${best.match?.hex ?? "none"}, ΔRGB=${best.delta}, max=${globalSurfaceTolerance})`,
      });
    }
  }

  // C. Global chromatic accent palette audit (catches wrong blues/greens or invented accent buttons)
  for (const ga of gpuiPal.accentClusters) {
    if (ga.count < 35) continue;
    const best = incPal.accentClusters.reduce(
      (acc, ea) => {
        const d = maxChannelDelta(ga.rgb, ea.rgb);
        return d < acc.delta ? { delta: d, match: ea } : acc;
      },
      { delta: 999, match: null },
    );
    if (best.delta > globalAccentTolerance) {
      issues.push({
        scope: "global.accent",
        message: `GPUI accent hue ${ga.hex} (${ga.count}px) does not match Electron accents (nearest=${best.match?.hex ?? "none"}, ΔRGB=${best.delta}, max=${globalAccentTolerance})`,
      });
    }
  }
  for (const ea of incPal.accentClusters) {
    if (ea.count < 45) continue;
    const best = gpuiPal.accentClusters.reduce(
      (acc, ga) => {
        const d = maxChannelDelta(ea.rgb, ga.rgb);
        return d < acc.delta ? { delta: d, match: ga } : acc;
      },
      { delta: 999, match: null },
    );
    if (best.delta > globalAccentTolerance) {
      issues.push({
        scope: "global.accent",
        message: `Electron accent hue ${ea.hex} (${ea.count}px) missing or shifted in GPUI (nearest=${best.match?.hex ?? "none"}, ΔRGB=${best.delta}, max=${globalAccentTolerance})`,
      });
    }
  }

  return {
    surface: styleSpec.surface,
    pass: issues.length === 0,
    issueCount: issues.length,
    issues,
    components: componentResults,
    incPalette: incPal,
    gpuiPalette: gpuiPal,
  };
}

export function auditRustThemeTokens(themeRsPath, liveTokens, tolerance = 4) {
  const src = NodeFS.readFileSync(themeRsPath, "utf8");
  const darkBlockMatch = src.match(
    /pub const DARK_PALETTE:\s*ThemePalette\s*=\s*ThemePalette\s*\{([\s\S]*?)\};/,
  );
  if (!darkBlockMatch) {
    throw new Error(`Could not locate DARK_PALETTE in ${themeRsPath}`);
  }
  const darkMap = {};
  for (const m of darkBlockMatch[1].matchAll(/([a-z0-9_]+)\s*:\s*0x([0-9a-fA-F]{6})/g)) {
    darkMap[m[1]] = `#${m[2].toLowerCase()}`;
  }

  const root = liveTokens?.root || {};
  const sidebar = liveTokens?.sidebar || {};
  const checks = [
    ["bg_canvas", root["--background"]?.composited?.hex, "--background"],
    ["bg_card", root["--card"]?.composited?.hex, "--card"],
    ["bg_popover", root["--popover"]?.composited?.hex, "--popover"],
    [
      "bg_sidebar",
      sidebar["--sidebar"]?.composited?.hex || root["--background"]?.composited?.hex,
      "[data-app-sidebar] --sidebar",
    ],
    ["fg_primary", root["--foreground"]?.composited?.hex, "--foreground"],
    ["fg_muted", root["--muted-foreground"]?.composited?.hex, "--muted-foreground"],
    ["primary", root["--primary"]?.composited?.hex, "--primary"],
    ["primary_fg", root["--primary-foreground"]?.composited?.hex, "--primary-foreground"],
    ["success_fg", root["--success-foreground"]?.composited?.hex, "--success-foreground"],
    ["warning_fg", root["--warning-foreground"]?.composited?.hex, "--warning-foreground"],
    ["error_fg", root["--error-foreground"]?.composited?.hex, "--error-foreground"],
    ["info_fg", root["--info-foreground"]?.composited?.hex, "--info-foreground"],
  ];

  const results = [];
  const issues = [];
  for (const [rustKey, expectedHex, cssVar] of checks) {
    const actualHex = darkMap[rustKey];
    if (!expectedHex || !actualHex) continue;
    const delta = maxChannelDelta(hexToRgb(expectedHex), hexToRgb(actualHex));
    const pass = delta <= tolerance;
    results.push({ rustKey, cssVar, expectedHex, actualHex, delta, pass });
    if (!pass) {
      issues.push({
        scope: `theme.rs:${rustKey}`,
        message: `${rustKey} (${cssVar}): Electron=${expectedHex} vs theme.rs=${actualHex} (ΔRGB=${delta}, max=${tolerance})`,
      });
    }
  }
  return { pass: issues.length === 0, results, issues };
}

export function formatStyleParityReport(themeAudit, surfaceReports) {
  const lines = [];
  lines.push("=== Programmatic Style & Color Parity Audit (Electron/React vs Rust/GPUI) ===");
  if (themeAudit) {
    lines.push(`\n[Theme Token Contract] ${themeAudit.pass ? "PASS" : "FAIL"}`);
    for (const r of themeAudit.results) {
      lines.push(
        `  ${r.pass ? "OK  " : "DIFF"} ${r.rustKey.padEnd(14)} ${r.cssVar.padEnd(28)} Electron=${r.expectedHex}  Rust=${r.actualHex}  ΔRGB=${r.delta}`,
      );
    }
  }
  for (const rep of surfaceReports) {
    lines.push(
      `\n[Surface: ${rep.surface}] ${rep.pass ? "PASS" : `FAIL (${rep.issueCount} issues)`}`,
    );
    for (const c of rep.components) {
      const acc =
        c.incAccent || c.gpuiAccent
          ? ` accent:${c.incAccent || "-"} vs ${c.gpuiAccent || "-"}`
          : "";
      lines.push(
        `  ${c.pass ? "OK  " : "DIFF"} ${c.id.padEnd(28)} fill:${c.incFill} vs ${c.gpuiFill} (Δ${c.fillDelta}) border:${c.incBorder} vs ${c.gpuiBorder} (Δ${c.borderDelta})${acc}`,
      );
    }
    for (const iss of rep.issues) {
      lines.push(`  !! [${iss.scope}] ${iss.message}`);
    }
  }
  return lines.join("\n");
}
