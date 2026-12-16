// Uses the same isolated API/realtime fixtures as the README capture workflow.
// CITADEL_SCREENSHOT_OUTPUT=/tmp/citadel-portal node docs/scripts/capture-guide-screenshots.mjs portal
import fs from "node:fs/promises";
import path from "node:path";
import { openNetworkMap } from "./feature-screenshots.mjs";
import { clearSidebarHover, expectDashboardCapture, showSecurity, showStackFiles } from "./readme-screenshots.mjs";
import { saveScreenshot } from "./screenshot-output.mjs";

export async function capturePortal({ page, origin, expect, data }) {
  const output = process.env.CITADEL_SCREENSHOT_OUTPUT;
  if (!output) throw new Error("Set CITADEL_SCREENSHOT_OUTPUT to the capture directory.");
  await fs.mkdir(output, { recursive: true });
  await page.setViewportSize({ width: 1600, height: 900 });
  for (const theme of ["light", "dark"]) {
    data.preferences.theme = theme === "dark" ? "Dark" : "Light";
    for (const [view, route, ready] of [
      ["files", `/stacks/edit/${data.stack.id}#config`, "Storefront"],
      ["networks", `/stacks/edit/${data.stack.id}/`, "Storefront"],
      ["security", `/platforms/edit/${data.platforms[1].id}#security`, "Production Swarm"],
      ["dashboard", "/", data.dashboard],
    ]) {
      await page.goto(origin + route, { waitUntil: "networkidle" });
      await expect(page.getByText(ready, { exact: true }).first()).toBeVisible();
      if (view === "dashboard") await expectDashboardCapture(page, expect);
      if (view === "files") await showStackFiles(page, expect);
      if (view === "security") await showSecurity(page, expect);
      if (view === "networks") {
        const sheet = await openNetworkMap(page, expect);
        await expect(sheet.locator(".react-flow")).toHaveClass(new RegExp(`\\b${theme}\\b`));
      }
      await expect(page.locator("html")).toHaveClass(new RegExp(theme));
      await expect(page.locator("html")).toHaveAttribute("data-theme-color", "blue");
      await expect(page.getByText("Live updates unavailable", { exact: false })).toHaveCount(0);
      await page.evaluate(() => document.fonts.ready);
      await expect(page.locator('div[style*="position: fixed"][style*="height: 2px"] > div').first()).toHaveCSS("width", "0px");
      await clearSidebarHover(page, expect);
      const basename = `${view}-blue-${theme}`;
      const pngPath = path.join(output, `${basename}.png`);
      await saveScreenshot(page, { path: pngPath });
      const source = `data:image/png;base64,${(await fs.readFile(pngPath)).toString("base64")}`;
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
      console.log(`Captured ${basename}`);
    }
  }
}
