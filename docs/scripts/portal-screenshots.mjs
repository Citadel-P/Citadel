// Uses the same isolated API/realtime fixtures as the README capture workflow.
// CITADEL_SCREENSHOT_OUTPUT=/tmp/citadel-portal node docs/scripts/capture-guide-screenshots.mjs portal
import fs from "node:fs/promises";
import path from "node:path";
import { openNetworkMap } from "./feature-screenshots.mjs";
import { clearSidebarHover, expectDashboardCapture, showSecurity, showStackFiles, showStats } from "./readme-screenshots.mjs";
import { saveScreenshot } from "./screenshot-output.mjs";

export async function capturePortal({ page, origin, expect, data }) {
  const output = process.env.CITADEL_SCREENSHOT_OUTPUT;
  if (!output) throw new Error("Set CITADEL_SCREENSHOT_OUTPUT to the capture directory.");
  await fs.mkdir(output, { recursive: true });
  await page.setViewportSize({ width: 1600, height: 900 });
  for (const theme of ["light", "dark"]) {
    data.preferences.theme = theme === "dark" ? "Dark" : "Light";
    for (const [view, route, ready] of [
      ["monitoring", data.statsPath, "CPU Usage"],
      ["files", `/stacks/edit/${data.stack.id}#config`, "Storefront"],
      ["networks", `/stacks/edit/${data.stack.id}/`, "Storefront"],
      ["security", `/platforms/edit/${data.platforms[1].id}#security`, "Production Swarm"],
      ["dashboard", "/", data.dashboard],
    ]) {
      await page.goto(origin + route, { waitUntil: "networkidle" });
      await expect(page.getByText(ready, { exact: true }).first()).toBeVisible();
      if (view === "monitoring") await showStats(page, expect);
      if (view === "dashboard") await expectDashboardCapture(page, expect);
      if (view === "files") await showStackFiles(page, expect);
      if (view === "security") await showSecurity(page, expect);
      if (view === "networks") {
        const sheet = await openNetworkMap(page, expect);
        await expect(sheet.locator(".react-flow")).toHaveClass(new RegExp(`\\b${theme}\\b`));
      }
      await expectCaptureReady(page, expect, theme);
      await clearSidebarHover(page, expect);
      const basename = `${view}-blue-${theme}`;
      const pngPath = path.join(output, `${basename}.png`);
      await saveScreenshot(page, { path: pngPath });
      await writePreview(page, output, basename, pngPath);
      console.log(`Captured ${basename}`);
    }
  }
}

async function expectCaptureReady(page, expect, theme) {
  await expect(page.locator("[data-sonner-toast]")).toHaveCount(0);
  await expect(page.locator("html")).toHaveClass(new RegExp(theme));
  await expect(page.locator("html")).toHaveAttribute("data-theme-color", "blue");
  await expect(page.getByText("Live updates unavailable", { exact: false })).toHaveCount(0);
  await page.evaluate(() => document.fonts.ready);
  await expect(page.locator('div[style*="position: fixed"][style*="height: 2px"] > div').first()).toHaveCSS("width", "0px");
}

async function pngSource(file) {
  return `data:image/png;base64,${(await fs.readFile(file)).toString("base64")}`;
}

async function writePreview(page, output, basename, pngPath) {
  const source = await pngSource(pngPath);
  // Encode and downsample the real capture; do not alter the product UI.
  for (const width of [960, 1920]) {
    const encoded = await page.evaluate(async ({ source, width }) => {
      const image = new Image();
      image.src = source;
      await image.decode();
      const canvas = document.createElement("canvas");
      canvas.width = width;
      canvas.height = width * image.height / image.width;
      canvas.getContext("2d").drawImage(image, 0, 0, canvas.width, canvas.height);
      return canvas.toDataURL("image/webp", 0.94).split(",")[1];
    }, { source, width });
    await fs.writeFile(path.join(output, `${basename}-${width}.webp`), Buffer.from(encoded, "base64"));
  }
}

// Run the mobile capture with CITADEL_SCREENSHOT_OUTPUT to also build the website slide.
export async function captureMobile({ page, origin, root, expect, data }) {
  const output = process.env.CITADEL_SCREENSHOT_OUTPUT;
  await page.setViewportSize({ width: 390, height: 844 });
  for (const theme of ["light", "dark"]) {
    data.preferences.theme = theme === "dark" ? "Dark" : "Light";
    const screens = [];
    for (const [view, route, ready] of [
      ["dashboard", "/", data.dashboard],
      ["containers", `/platforms/${data.platforms[0].id}/containers`, "storefront-web"],
      ["stack", `/stacks/edit/${data.stack.id}#services`, "Storefront"],
    ]) {
      await page.goto(origin + route, { waitUntil: "networkidle" });
      await expect(page.getByText(ready, { exact: true }).first()).toBeVisible();
      if (view === "dashboard") {
        await expect(page.getByRole("region", { name: "CPU usage" }).locator(".recharts-area-curve")).toBeVisible();
      } else if (view === "containers") {
        await page.getByRole("row", { name: /storefront-web/ }).getByRole("checkbox").check();
        await expect(page.getByRole("button", { name: "Actions", exact: true })).toBeInViewport();
      } else {
        await expect(page.getByText("Ready to accept connections tcp", { exact: false })).toBeVisible();
      }
      await expectCaptureReady(page, expect, theme);
      const name = `mobile-${view}${theme === "dark" ? "-dark" : ""}`;
      const file = path.join(root, "docs/public/screenshots", name + ".png");
      await saveScreenshot(page, { path: file });
      screens.push(file);
      console.log(`Captured ${name}`);
    }
    if (output) await mobileSlide(page.context().browser(), screens, theme, output);
  }
}

async function mobileSlide(browser, screens, theme, output) {
  await fs.mkdir(output, { recursive: true });
  const basename = `mobile-blue-${theme}`;
  const file = path.join(output, basename + ".png");
  const sources = await Promise.all(screens.map(pngSource));
  const slide = await browser.newPage({ viewport: { width: 1920, height: 1080 } });
  try {
    await slide.setContent(`<style>
      body { margin: 0; height: 100vh; display: flex; justify-content: center;
        align-items: center; gap: 94px; background: ${theme === "dark" ? "#191e2a" : "#eef3fc"} }
      img { height: 988px; border: 9px solid #252b36; border-radius: 40px;
        box-shadow: 0 0 0 2px #838b98, 0 18px 34px -12px #0f172a55 }
    </style>${sources.map(src => `<img src="${src}">`).join("")}`);
    await saveScreenshot(slide, { path: file });
    await writePreview(slide, output, basename, file);
  } finally {
    await slide.close();
  }
}
