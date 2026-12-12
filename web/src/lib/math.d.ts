/** A LaTeX formula as MathML, inside a `span.mathblock` when `display`; null when it can't be read. */
export function texToMathML(src: string, display: boolean): string | null
