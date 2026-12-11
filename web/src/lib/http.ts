// Every request the page makes to its server goes through `request`: with the page's header, and
// a refusal thrown as an error that carries its status.

/** The header that says a request is the page's own. The server's page-only routes require it. */
const PAGE = { 'X-Nektar-UI': '1' }

/** A request the server refused: what it said, and the HTTP status. */
export class RequestError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message)
  }
}

/** What a refusal says: the server's `error`, in either of its two shapes, or the status. */
async function errorText(r: Response): Promise<string> {
  try {
    const b = (await r.json()) as { error?: { message?: string } | string }
    if (typeof b.error === 'string') return b.error
    return b.error?.message || `${r.status} ${r.statusText}`
  } catch {
    return `${r.status} ${r.statusText}`
  }
}

/** Asks the server; throws a `RequestError` unless it answers 2xx. */
export async function request(path: string, init?: RequestInit): Promise<Response> {
  const response = await fetch(path, { ...init, headers: { ...PAGE, ...init?.headers } })
  if (!response.ok) throw new RequestError(await errorText(response), response.status)
  return response
}

/** The JSON at a path. */
export const getJson = async <T>(path: string): Promise<T> => (await request(path)).json()

/** What the server answers to JSON sent to a path. */
export const postJson = async <T>(path: string, body: unknown): Promise<T> =>
  (
    await request(path, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    })
  ).json()
