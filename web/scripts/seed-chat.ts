// Seeds a running Nektar with one long chat, for the chat view with hundreds of messages:
// questions, some with a picture, and replies of long Markdown with headings, lists, a table,
// code and math, their reasoning, and steps (code run, a web search, a picture made). The e2e
// tests seed a shorter one with it (e2e/chat-paging.spec.ts); by hand it seeds a debug build's
// .dev-data:
//
//     node scripts/seed-chat.ts http://127.0.0.1:8790 [QUESTIONS] [ID]
import { picture, storeRequest, upload } from './seed.ts'

export interface ChatSeeding {
  /** the chat's id, and its title */
  id: string
  title: string
  /** how many questions, each with its reply */
  questions: number
  /** every how many questions one has a picture, and every how many replies one makes one: 0
   * for none */
  pictures: number
}

const DEFAULTS: ChatSeeding = { id: 'long', title: 'A long chat', questions: 300, pictures: 5 }

const LANGUAGES = ['python', 'rust', 'typescript', 'bash']

export const code = (n: number) =>
  ({
    python: `def tally(rows):\n    """Counts the rows of answer ${n}."""\n    seen = {}\n    for row in rows:\n        seen[row] = seen.get(row, 0) + 1\n    return sorted(seen.items(), key=lambda kv: -kv[1])\n\nprint(tally(["a", "b", "a"]))`,
    rust: `fn tally(rows: &[&str]) -> Vec<(String, usize)> {\n    // answer ${n}\n    let mut seen = std::collections::HashMap::new();\n    for row in rows {\n        *seen.entry(row.to_string()).or_insert(0) += 1;\n    }\n    let mut out: Vec<_> = seen.into_iter().collect();\n    out.sort_by(|a, b| b.1.cmp(&a.1));\n    out\n}`,
    typescript: `export function tally(rows: string[]): [string, number][] {\n  // answer ${n}\n  const seen = new Map<string, number>()\n  for (const row of rows) seen.set(row, (seen.get(row) ?? 0) + 1)\n  return [...seen].sort((a, b) => b[1] - a[1])\n}`,
    bash: `# answer ${n}\nsort rows.txt | uniq -c | sort -rn | head -20\nfor f in *.csv; do\n  wc -l "$f"\ndone`,
  })[LANGUAGES[n % LANGUAGES.length]!]!

/** A long answer: about four thousand characters of Markdown. */
export function answer(n: number): string {
  const language = LANGUAGES[n % LANGUAGES.length]!
  return `## Answer ${n}: what the numbers say

Here is a longer look at question ${n}, with the working shown. The short version: the counts
settle after the first few hundred rows, and the rest is **noise**, though *some* of it is worth a
second look. See [the notes](https://example.com/notes/${n}) for where the data came from.

### The steps

1. Read the rows, and drop the empty ones.
2. Count each value, then sort by count, the most first.
3. Compare the top ten with last week's: a value that moved more than \`3σ\` is flagged.
4. Write the table below, and a chart of the top ten.

- The mean is $\\mu = \\frac{1}{n}\\sum_{i=1}^{n} x_i$, and the spread $\\sigma = \\sqrt{\\frac{1}{n}\\sum (x_i - \\mu)^2}$.
- A value is flagged when $|x - \\mu| > 3\\sigma$, about ${(n % 7) + 1} in a thousand.
- Nothing here needs more than a pass over the rows: $O(n \\log n)$ with the sort.

$$
\\hat{\\beta} = (X^\\top X)^{-1} X^\\top y, \\qquad R^2 = 1 - \\frac{\\sum_i (y_i - \\hat{y}_i)^2}{\\sum_i (y_i - \\bar{y})^2}
$$

### The code

\`\`\`${language}
${code(n)}
\`\`\`

### The table

| Value | Count | Last week | Change |
| --- | ---: | ---: | ---: |
| alpha | ${120 + n} | ${110 + n} | +${10} |
| beta | ${98 + (n % 13)} | 101 | ${(n % 13) - 3} |
| gamma | ${77 + (n % 5)} | 80 | ${(n % 5) - 3} |
| delta | 41 | 39 | +2 |
| epsilon | 12 | 30 | −18 |

> A quoted line from the source, for the reader to check: "the counts are taken at noon, every
> day, from the same ${n % 3 === 0 ? 'three' : 'two'} stations".

### What to do next

Look at **epsilon** first: its drop is the only one past the flag. Then run the same code on the
older files, and compare. ${'The rest of the values behave as they did before, and need nothing more than the weekly check. '.repeat(6)}`
}

const question = (n: number) =>
  `Question ${n}: can you count the values in the attached rows, compare them with last week's, and explain what changed? Show the code, and the maths behind the flag.`

/** Seeds the chat: `questions` questions and their replies, a minute apart, the last now. */
export async function seedChat(base: string, options: Partial<ChatSeeding> = {}) {
  const { id, title, questions, pictures } = { ...DEFAULTS, ...options }
  const now = Date.now()
  const start = now - questions * 2 * 60_000
  const path = '/conversations/' + encodeURIComponent(id)
  const leaf = `a${questions - 1}`
  const meta = { title, created: start, updated: now, leaf }
  await storeRequest(base, path, 'PUT', JSON.stringify(meta))
  const put = (message: Record<string, unknown> & { id: string }) =>
    storeRequest(base, `${path}/messages/${message.id}`, 'PUT', JSON.stringify(message))
  for (let n = 0; n < questions; n++) {
    const asked = pictures && n % pictures === 0
    const images = asked ? [await upload(base, picture(n, 320, 240), 'image/png')] : []
    await put({
      id: `q${n}`,
      parent: n ? `a${n - 1}` : null,
      created: start + n * 120_000,
      role: 'user',
      content: question(n),
      ...(images.length ? { images } : {}),
    })
    const made = pictures && n % pictures === 2
    const drawn = made ? await upload(base, picture(n + 100_000, 512, 384), 'image/png') : null
    const steps: object[] = [
      { kind: 'search', q: `values ${n} last week`, state: 'ok', results: [] },
      {
        kind: 'run',
        language: 'python',
        code: code(n % 4 === 0 ? n : 0),
        state: 'ok',
        exit: 0,
        stdout: `[('a', 2), ('b', 1)]\nrows: ${1000 + n}\n`,
      },
    ]
    if (drawn) steps.push({ kind: 'image', state: 'ok', pictures: [drawn] })
    await put({
      id: `a${n}`,
      parent: `q${n}`,
      created: start + n * 120_000 + 60_000,
      role: 'assistant',
      content: answer(n),
      reasoning: `The user wants counts for question ${n}. ${'I should read the rows, count them, then compare. '.repeat(8)}`,
      finish: 'stop',
      stats: { out: 900 + n, tps: 40 },
      steps,
      ...(drawn
        ? { files: [{ name: `chart-${n}.png`, mime: 'image/png', size: 1, hash: drawn }] }
        : {}),
    })
  }
}

if (import.meta.main) {
  const [base, questions, id] = process.argv.slice(2)
  if (!base) {
    console.error('usage: node scripts/seed-chat.ts URL [QUESTIONS] [ID]')
    process.exit(2)
  }
  const started = performance.now()
  const options: Partial<ChatSeeding> = {}
  if (questions) options.questions = Number(questions)
  if (id) options.id = id
  await seedChat(base.replace(/\/$/, ''), options)
  console.log(`seeded in ${Math.round((performance.now() - started) / 1000)} s`)
}
