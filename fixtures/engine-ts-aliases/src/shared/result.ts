export interface User {
  id: string;
  name: string;
}

export enum Status {
  NotFound = 404,
  Invalid = 422,
}

export class HttpError extends Error {
  constructor(
    public readonly status: Status,
    message: string,
  ) {
    super(message);
  }
}
