// Draws the picture that shows when somebody shares a link, one for every page.
import type { APIRoute } from "astro";
import { readFileSync } from "node:fs";
import { Resvg } from "@resvg/resvg-js";
import satori from "satori";
import { brand } from "../../settings";
import { allTitles } from "../../pages";

const file = "node_modules/@fontsource/barlow-semi-condensed/files/barlow-semi-condensed-latin-600-normal.woff2";
const fonts = [{ name: "Barlow", data: readFileSync(file), weight: 600 as const }];
const mark = `data:image/svg+xml;base64,${readFileSync("public/favicon.svg").toString("base64")}`;

export async function getStaticPaths() {
  return [...(await allTitles())].map(([path, title]) => ({ params: { page: path === "/" ? "home" : path.slice(1) }, props: { title } }));
}

const box = (style: object, children?: unknown) => ({ type: "div", props: { style: { display: "flex", ...style }, children } });

export const GET: APIRoute = async ({ props }) => {
  const title = String(props.title);
  const picture = box({ width: 1200, height: 630, background: "#fff", position: "relative", fontFamily: "Barlow" }, [
    { type: "svg", props: { width: 1200, height: 630, viewBox: "0 0 1200 630", style: { position: "absolute", top: 0, left: 0 }, children: { type: "path", props: { d: "M0 400 1200 560V630H0z", fill: brand.theme } } } },
    box({ flexDirection: "column", padding: "72px 80px", width: 1200 }, [
      box({ alignItems: "center", gap: 20, fontSize: 40, color: "#0e1f1d" }, [{ type: "img", props: { src: mark, width: 60, height: 60 } }, brand.name]),
      box({ marginTop: 44, fontSize: title.length > 48 ? 72 : 88, lineHeight: 1.05, color: "#0e1f1d", maxWidth: 980 }, title),
    ]),
  ]);
  const svg = await satori(picture as never, { width: 1200, height: 630, fonts });
  return new Response(new Uint8Array(new Resvg(svg).render().asPng()), { headers: { "Content-Type": "image/png" } });
};
