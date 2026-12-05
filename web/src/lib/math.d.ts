/** Cuts each LaTeX formula out of `text`, leaving a mark that HTML escaping keeps. */
export function mathCut(text: string): { s: string; list: string[] }
/** Puts the formulas, as MathML, back in place of their marks. */
export function mathPut(html: string, list: string[]): string
