// Texts of the web pages in two languages.
export const ru = navigator.language.startsWith("ru");
export const T = (en: string, r: string) => (ru ? r : en);
export const when = (t: number) => {
  const s = (Date.now() - t) / 1000, f = new Intl.RelativeTimeFormat(ru ? "ru" : "en", { numeric: "auto" });
  return s < 90 ? T("just now", "только что") : s < 5400 ? f.format(-Math.round(s / 60), "minute") : s < 129600 ? f.format(-Math.round(s / 3600), "hour") : f.format(-Math.round(s / 86400), "day");
};
