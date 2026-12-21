import { afterAll, beforeAll, describe, expect, it } from "vitest";
import * as fs from "node:fs";
import * as http from "node:http";
import * as path from "node:path";
import type { AddressInfo } from "node:net";
import { createServer } from "../src/server";
import { AppError } from "../src/error";

const TESTFILES = path.resolve(__dirname, "../../testfiles");
const AUDIO = "audio/suzume_no_tojimari.mp3";
const VIDEO = "video/1416529-sd_640_360_30fps.mp4";
const SCORM_PLAIN = "scorm/ContentPackagingSingleSCO_SCORM11.zip";
const SCORM_MEDIA = "scorm/masteryscore_framed.zip";
const SCORM_MULTI = "scorm/employee-health-and-wellness-sample-course-scorm12-0B2a3WZM.zip";
const UNSUPPORTED = "scorm/SequencingForcedSequential_SCORM20043rdEdition/XMLSchema.dtd";

let api: http.Server;
let files: http.Server;
let apiUrl: string;
let filesUrl: string;

function listen(server: http.Server): Promise<string> {
  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      resolve(`http://127.0.0.1:${(server.address() as AddressInfo).port}`);
    });
  });
}

beforeAll(async () => {
  api = http.createServer(createServer());
  files = http.createServer((req, res) => {
    const file = path.join(TESTFILES, decodeURIComponent(new URL(req.url!, "http://x").pathname));
    if (!fs.existsSync(file)) {
      res.statusCode = 404;
      res.end();
      return;
    }
    res.end(fs.readFileSync(file));
  });
  apiUrl = await listen(api);
  filesUrl = await listen(files);
});

afterAll(() => {
  api.close();
  files.close();
});

async function postJson(body: unknown) {
  const res = await fetch(`${apiUrl}/duration`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  return { status: res.status, body: (await res.json()) as any };
}

async function upload(entries: [string, string][], format?: string) {
  const form = new FormData();
  if (format) form.append("format", format);
  for (const [name, testfile] of entries) {
    form.append("files", new Blob([fs.readFileSync(path.join(TESTFILES, testfile))]), name);
  }
  const res = await fetch(`${apiUrl}/duration/upload`, { method: "POST", body: form });
  return { status: res.status, body: (await res.json()) as any };
}

describe("GET /health", () => {
  it("returns ok", async () => {
    const res = await fetch(`${apiUrl}/health`);
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ status: "ok" });
  });
});

describe("POST /duration", () => {
  it("returns the duration for a fileUrl", async () => {
    const { status, body } = await postJson({ fileUrl: `${filesUrl}/${AUDIO}` });
    expect(status).toBe(200);
    expect(body.duration).toBe("00:00:24");
  });

  it("honours the format parameter and ignores the query string", async () => {
    const { body } = await postJson({
      fileUrl: `${filesUrl}/${AUDIO}?token=1`,
      format: "MM:SS",
    });
    expect(body.duration).toBe("00:24");

    const hhmm = await postJson({ fileUrl: `${filesUrl}/${VIDEO}`, format: "HH:MM" });
    expect(hhmm.body.duration).toBe("00:00");
  });

  it("analyses a SCORM package without media", async () => {
    const { status, body } = await postJson({ fileUrl: `${filesUrl}/${SCORM_PLAIN}` });
    expect(status).toBe(200);
    expect(typeof body.scormAnalysis.wordCount).toBe("number");
    expect(typeof body.duration).toBe("string");
  });

  it("uses media duration for a SCORM package with media", async () => {
    const { status, body } = await postJson({ fileUrl: `${filesUrl}/${SCORM_MEDIA}` });
    expect(status).toBe(200);
    expect(body.duration).not.toBe("00:00:00");
    expect(typeof body.estimatedDuration).toBe("string");
    expect(body.scormAnalysis).toBeDefined();
  });

  it("sums a files list and warns on unsupported types", async () => {
    const { status, body } = await postJson({
      files: [
        AUDIO,
        SCORM_MEDIA,
        SCORM_PLAIN,
        "scorm/RuntimeBasicCalls_SCORM12.zip",
        UNSUPPORTED,
      ].map((f) => `${filesUrl}/${f}`),
    });
    expect(status).toBe(200);
    expect(body.files.length).toBeGreaterThanOrEqual(5);
    expect(typeof body.estimatedDuration).toBe("string");
    expect(body.warnings.some((w: string) => w.includes("XMLSchema.dtd"))).toBe(true);
  });

  it("sums plain media without warnings or an estimate", async () => {
    const { status, body } = await postJson({
      files: [`${filesUrl}/${AUDIO}`, `${filesUrl}/${VIDEO}`],
      format: "MM:SS",
    });
    expect(status).toBe(200);
    expect(body.duration).toBe("00:36");
    expect(body.warnings).toEqual([]);
    expect(body.estimatedDuration).toBeUndefined();
  });

  it("rejects an empty files list", async () => {
    const { status, body } = await postJson({ files: [] });
    expect(status).toBe(400);
    expect(body.error).toBe("No files provided");
  });

  it("rejects a body without fileUrl or files", async () => {
    const { status, body } = await postJson({ format: "MM:SS" });
    expect(status).toBe(400);
    expect(body.error).toBe("Provide either 'fileUrl' or 'files' in the request body");
  });

  it("returns 400 when the download is not found", async () => {
    const { status, body } = await postJson({ fileUrl: `${filesUrl}/missing.mp3` });
    expect(status).toBe(400);
    expect(body.error).toContain("Failed to download");
  });

  it("returns 500 when the host is unreachable", async () => {
    const { status, body } = await postJson({ fileUrl: "http://127.0.0.1:1/a.mp3" });
    expect(status).toBe(500);
    expect(typeof body.error).toBe("string");
  });

  it("returns 400 for an unsupported file type", async () => {
    const { status, body } = await postJson({ fileUrl: `${filesUrl}/${UNSUPPORTED}` });
    expect(status).toBe(400);
    expect(body.error).toContain("Unsupported file type");
  });
});

describe("POST /duration/upload", () => {
  it("handles a single media file", async () => {
    const { status, body } = await upload([["clip.mp3", AUDIO]]);
    expect(status).toBe(200);
    expect(body.duration).toBe("00:00:24");
  });

  it("honours the format field", async () => {
    const { body } = await upload([["clip.mp3", AUDIO]], "MM:SS");
    expect(body.duration).toBe("00:24");
  });

  it("handles a single SCORM zip without media", async () => {
    const { status, body } = await upload([["course.zip", SCORM_PLAIN]]);
    expect(status).toBe(200);
    expect(typeof body.scormAnalysis.wordCount).toBe("number");
  });

  it("handles a single SCORM zip with media", async () => {
    const { status, body } = await upload([["course.zip", SCORM_MEDIA]]);
    expect(status).toBe(200);
    expect(body.duration).not.toBe("00:00:00");
    expect(typeof body.estimatedDuration).toBe("string");
  });

  it("handles a single SCORM zip with several media files", async () => {
    const { status, body } = await upload([["course.zip", SCORM_MULTI]]);
    expect(status).toBe(200);
    expect(body.scormAnalysis).toBeDefined();
  });

  it("handles multiple files and warns on unsupported ones", async () => {
    const { status, body } = await upload([
      ["a.mp3", AUDIO],
      ["b.mp4", VIDEO],
      ["course.zip", SCORM_MEDIA],
      ["notes.txt", AUDIO],
    ]);
    expect(status).toBe(200);
    expect(body.files.length).toBeGreaterThanOrEqual(4);
    expect(typeof body.estimatedDuration).toBe("string");
    expect(body.warnings.some((w: string) => w.includes("notes.txt"))).toBe(true);
  });

  it("rejects a request without files", async () => {
    const { status, body } = await upload([], "MM:SS");
    expect(status).toBe(400);
    expect(body.error).toBe("No files uploaded");
  });

  it("rejects an unsupported single file", async () => {
    const { status, body } = await upload([["notes.txt", AUDIO]]);
    expect(status).toBe(400);
    expect(body.error).toContain("Unsupported file type");
  });
});

describe("AppError", () => {
  it("maps kinds to status codes and JSON", () => {
    expect(AppError.badRequest("x").statusCode).toBe(400);
    expect(AppError.unsupportedFileType("x").statusCode).toBe(400);
    expect(AppError.internal("boom").statusCode).toBe(500);
    expect(AppError.internal("boom").toJSON()).toEqual({ error: "boom" });
  });
});
