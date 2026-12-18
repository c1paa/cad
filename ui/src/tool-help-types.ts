export interface ToolHelpCopy {
  summary: string;
  steps: string[];
}

/** SVG is authored in this repository, never sourced from a document, add-on or URL. */
export interface ToolHelp {
  en: ToolHelpCopy;
  ru: ToolHelpCopy;
  svg: string;
}
