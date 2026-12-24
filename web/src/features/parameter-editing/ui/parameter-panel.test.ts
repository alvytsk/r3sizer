import i18next from "i18next";
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { I18nextProvider, initReactI18next } from "react-i18next";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@/shared/api", () => ({}));

import { useExportPrefsStore } from "@/entities/export-preferences";
import { useImageStore } from "@/entities/images";
import en from "../../../../public/locales/en.json";
import { ParameterPanel } from "./parameter-panel";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  useExportPrefsStore.getState().setStripAiMetadata(false);
});

it("toggles AI metadata removal without asking for a reprocess", () => {
  const i18n = i18next.createInstance();
  i18n.use(initReactI18next).init({ lng: "en", resources: { en: { translation: en } } });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  act(() => {
    root.render(createElement(I18nextProvider, { i18n }, createElement(ParameterPanel)));
  });
  const label = [...container.querySelectorAll("label")].find(
    (l) => l.textContent === "Remove AI metadata",
  );
  const paramsVersion = useImageStore.getState().paramsVersion;
  expect(useExportPrefsStore.getState().stripAiMetadata).toBe(false);

  act(() => label?.click());

  expect(useExportPrefsStore.getState().stripAiMetadata).toBe(true);
  expect(JSON.parse(localStorage.getItem("r3sizer-prefs") ?? "{}").stripAiMetadata).toBe(true);
  expect(useImageStore.getState().paramsVersion).toBe(paramsVersion);
});
