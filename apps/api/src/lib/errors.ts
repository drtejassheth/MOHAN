export class ApiError extends Error {
  constructor(
    public readonly status: number,
    public readonly code: string,
    message: string,
    public readonly details?: unknown,
  ) {
    super(message);
  }
}

export const unauthenticated = (msg = 'Authentication required') => new ApiError(401, 'unauthenticated', msg);
export const forbidden = (msg = 'Not permitted') => new ApiError(403, 'forbidden', msg);
export const notFound = (what = 'Resource') => new ApiError(404, 'not_found', `${what} not found`);
export const conflict = (code: string, msg: string, details?: unknown) => new ApiError(409, code, msg, details);
export const badRequest = (msg: string, details?: unknown) => new ApiError(400, 'validation_failed', msg, details);

/** Postgres unique_violation */
export function isUniqueViolation(e: unknown): boolean {
  return typeof e === 'object' && e !== null && (e as { code?: string }).code === '23505';
}
