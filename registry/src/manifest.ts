// gitport.toml parsing, validation (SPEC §1-§4) and risk scoring (SPEC §6).
// Must agree with the Rust CLI on every spec/fixtures/*.toml case.
import { parse as parseToml } from "smol-toml";

export const SUPPORTED_SCHEMA = 1;
export const KINDS = ["mcp-server", "cli", "workflow", "skill"] as const;
export const RUNTIMES = ["node", "python", "rust", "go", "binary", "docker", "wasm", "shell"] as const;
export const TRANSPORTS = ["stdio", "http"] as const;

export type Kind = (typeof KINDS)[number];
export type Runtime = (typeof RUNTIMES)[number];
export type Transport = (typeof TRANSPORTS)[number];

export interface SecretMeta {
  description?: string;
  required: boolean;
  url?: string;
}

/** Normalized manifest with defaults applied. */
export interface Manifest {
  schema: number;
  package: {
    name: string;
    version?: string;
    description?: string;
    kind: Kind;
    license?: string;
    homepage?: string;
    keywords: string[];
  };
  run: {
    runtime?: Runtime;
    command: string[];
    transport: Transport;
    port?: number;
    cwd: string;
    env: Record<string, string>;
  };
  install: {
    steps: string[][];
    /** null = not declared; the runtime default (§4) applies. */
    net: string[] | null;
  };
  ports: {
    net: string[];
    read: string[];
    write: string[];
    env: string[];
    exec: string[];
  };
  secrets: Record<string, SecretMeta>;
}

export interface ValidationResult {
  valid: boolean;
  errors: string[];
  warnings: string[];
  /** Present when valid. */
  manifest?: Manifest;
  /** The raw parsed TOML document (present whenever the TOML parsed). */
  raw?: Record<string, unknown>;
}

export type RiskCode =
  | "net-unrestricted"
  | "net-host"
  | "read-home"
  | "credential-path"
  | "write-workspace"
  | "write-home"
  | "env-secret"
  | "opaque-runtime"
  | "install-net-unrestricted"
  | "inferred";

export type Grade = "A" | "B" | "C" | "D" | "F";

export interface Risk {
  score: number;
  grade: Grade;
  reasons: RiskCode[];
}

export interface RiskItem {
  code: RiskCode;
  points: number;
}

const NAME_RE = /^[a-z0-9][a-z0-9-]{0,63}$/;
const ENV_RE = /^[A-Z_][A-Z0-9_]*$/;
const SEMVER_RE =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/;
const LABEL = "[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?";
const NET_RE = new RegExp(`^(?:\\*\\.)?(?:${LABEL}(?:\\.${LABEL})*|\\[[0-9a-f:.]+\\])(?::(\\d{1,5}))?$`, "i");

const KNOWN_KEYS: Record<string, readonly string[]> = {
  "": ["schema", "package", "run", "install", "ports", "secrets"],
  package: ["name", "version", "description", "kind", "license", "homepage", "keywords"],
  run: ["runtime", "command", "transport", "port", "cwd", "env"],
  install: ["steps", "net"],
  ports: ["net", "read", "write", "env", "exec"],
  secret: ["description", "required", "url"],
};

/** Runtime default for install.net (SPEC §4). */
export const DEFAULT_INSTALL_NET: Record<Runtime, string[]> = {
  node: ["registry.npmjs.org"],
  python: ["pypi.org", "files.pythonhosted.org"],
  rust: ["index.crates.io", "static.crates.io"],
  go: ["proxy.golang.org", "sum.golang.org"],
  docker: [],
  wasm: [],
  binary: [],
  shell: [],
};

function isTable(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v) && !(v instanceof Date);
}

function isStringArray(v: unknown): v is string[] {
  return Array.isArray(v) && v.every((x) => typeof x === "string");
}

/** True if `entry` is a well-formed ports.net / install.net entry (SPEC §2). */
export function isValidNetEntry(entry: string): boolean {
  if (entry === "*") return true;
  const m = NET_RE.exec(entry);
  if (!m) return false;
  if (m[1] !== undefined) {
    const port = Number(m[1]);
    if (port < 1 || port > 65535) return false;
  }
  return true;
}

export function parseManifest(text: string): ValidationResult {
  let raw: unknown;
  try {
    raw = parseToml(text);
  } catch (e) {
    const msg = e instanceof Error ? e.message.split("\n")[0] : String(e);
    return { valid: false, errors: [`TOML parse error: ${msg}`], warnings: [] };
  }
  return validateManifest(raw);
}

export function validateManifest(raw: unknown): ValidationResult {
  const errors: string[] = [];
  const warnings: string[] = [];
  if (!isTable(raw)) return { valid: false, errors: ["manifest must be a TOML table"], warnings };

  const unknownKeys = (table: Record<string, unknown>, known: readonly string[], prefix: string) => {
    for (const k of Object.keys(table)) if (!known.includes(k)) warnings.push(`unknown key \`${prefix}${k}\``);
  };
  const table = (key: string): Record<string, unknown> => {
    const v = raw[key];
    if (v === undefined) return {};
    if (!isTable(v)) {
      errors.push(`\`${key}\` must be a table`);
      return {};
    }
    unknownKeys(v, KNOWN_KEYS[key] ?? [], `${key}.`);
    return v;
  };
  const optString = (t: Record<string, unknown>, key: string, path: string): string | undefined => {
    const v = t[key];
    if (v === undefined) return undefined;
    if (typeof v !== "string") {
      errors.push(`\`${path}\` must be a string`);
      return undefined;
    }
    return v;
  };
  const strList = (t: Record<string, unknown>, key: string, path: string): string[] => {
    const v = t[key];
    if (v === undefined) return [];
    if (!isStringArray(v)) {
      errors.push(`\`${path}\` must be an array of strings`);
      return [];
    }
    return v;
  };

  unknownKeys(raw, KNOWN_KEYS[""]!, "");

  // schema
  const schema = raw.schema;
  if (schema === undefined) errors.push("missing `schema`");
  else if (schema !== SUPPORTED_SCHEMA)
    errors.push(`unsupported \`schema\` ${JSON.stringify(schema)} (this registry supports ${SUPPORTED_SCHEMA})`);

  // [package]
  const pkg = table("package");
  const name = pkg.name;
  if (name === undefined) errors.push("missing `package.name`");
  else if (typeof name !== "string" || !NAME_RE.test(name))
    errors.push(`malformed \`package.name\` ${JSON.stringify(name)} (must match ${NAME_RE.source})`);
  const version = optString(pkg, "version", "package.version");
  if (version !== undefined && !SEMVER_RE.test(version))
    warnings.push(`\`package.version\` ${JSON.stringify(version)} is not semver`);
  const description = optString(pkg, "description", "package.description");
  const license = optString(pkg, "license", "package.license");
  const homepage = optString(pkg, "homepage", "package.homepage");
  const keywords = strList(pkg, "keywords", "package.keywords");
  if (keywords.length > 10) warnings.push("`package.keywords` has more than 10 entries");
  let kind: Kind = "cli";
  if (pkg.kind !== undefined) {
    if (typeof pkg.kind === "string" && (KINDS as readonly string[]).includes(pkg.kind)) kind = pkg.kind as Kind;
    else errors.push(`unknown \`package.kind\` ${JSON.stringify(pkg.kind)} (expected one of ${KINDS.join(", ")})`);
  }

  // [run]
  if (raw.run === undefined) errors.push("missing `[run]` table");
  const run = table("run");
  let runtime: Runtime | undefined;
  if (run.runtime !== undefined) {
    if (typeof run.runtime === "string" && (RUNTIMES as readonly string[]).includes(run.runtime))
      runtime = run.runtime as Runtime;
    else errors.push(`unknown \`run.runtime\` ${JSON.stringify(run.runtime)} (expected one of ${RUNTIMES.join(", ")})`);
  }
  let command: string[] = [];
  if (run.command === undefined && raw.run !== undefined) errors.push("missing `run.command`");
  else if (run.command !== undefined) {
    if (!isStringArray(run.command)) errors.push("`run.command` must be an array of strings");
    else if (run.command.length === 0 || run.command[0] === "") errors.push("`run.command` is empty");
    else command = run.command;
  }
  let transport: Transport = "stdio";
  if (run.transport !== undefined) {
    if (typeof run.transport === "string" && (TRANSPORTS as readonly string[]).includes(run.transport))
      transport = run.transport as Transport;
    else errors.push(`unknown \`run.transport\` ${JSON.stringify(run.transport)} (expected stdio or http)`);
    if (kind !== "mcp-server") warnings.push("`run.transport` only applies to kind = \"mcp-server\"");
  }
  let port: number | undefined;
  if (run.port !== undefined) {
    if (typeof run.port === "number" && Number.isInteger(run.port) && run.port >= 1 && run.port <= 65535)
      port = run.port;
    else errors.push(`\`run.port\` must be an integer between 1 and 65535`);
  }
  if (transport === "http" && run.port === undefined) errors.push('`transport = "http"` requires `run.port`');
  const cwd = optString(run, "cwd", "run.cwd") ?? ".";
  const env: Record<string, string> = {};
  if (run.env !== undefined) {
    if (!isTable(run.env)) errors.push("`run.env` must be a table");
    else
      for (const [k, v] of Object.entries(run.env)) {
        if (typeof v === "string") env[k] = v;
        else errors.push(`\`run.env.${k}\` must be a string`);
      }
  }

  // [install]
  const install = table("install");
  let steps: string[][] = [];
  if (install.steps !== undefined) {
    if (Array.isArray(install.steps) && install.steps.every((s) => isStringArray(s) && s.length > 0))
      steps = install.steps as string[][];
    else errors.push("`install.steps` must be an array of non-empty argv arrays");
  }
  let installNet: string[] | null = null;
  if (install.net !== undefined) {
    installNet = strList(install, "net", "install.net");
    for (const e of installNet) if (!isValidNetEntry(e)) warnings.push(`malformed \`install.net\` entry ${JSON.stringify(e)}`);
  }

  // [ports]
  const ports = table("ports");
  const net = strList(ports, "net", "ports.net");
  for (const e of net) if (!isValidNetEntry(e)) errors.push(`malformed \`ports.net\` entry ${JSON.stringify(e)}`);
  const read = strList(ports, "read", "ports.read");
  const write = strList(ports, "write", "ports.write");
  const envPorts = strList(ports, "env", "ports.env");
  for (const e of envPorts)
    if (!ENV_RE.test(e)) errors.push(`malformed \`ports.env\` name ${JSON.stringify(e)} (must match ${ENV_RE.source})`);
  const exec = strList(ports, "exec", "ports.exec");

  // [secrets.*]
  const secrets: Record<string, SecretMeta> = {};
  if (raw.secrets !== undefined) {
    if (!isTable(raw.secrets)) errors.push("`secrets` must be a table");
    else
      for (const [k, v] of Object.entries(raw.secrets)) {
        if (!isTable(v)) {
          errors.push(`\`secrets.${k}\` must be a table`);
          continue;
        }
        unknownKeys(v, KNOWN_KEYS.secret!, `secrets.${k}.`);
        if (!envPorts.includes(k)) warnings.push(`\`secrets.${k}\` is not listed in \`ports.env\``);
        const meta: SecretMeta = { required: v.required === undefined ? true : v.required === true };
        if (v.required !== undefined && typeof v.required !== "boolean")
          errors.push(`\`secrets.${k}.required\` must be a boolean`);
        const d = optString(v, "description", `secrets.${k}.description`);
        const u = optString(v, "url", `secrets.${k}.url`);
        if (d !== undefined) meta.description = d;
        if (u !== undefined) meta.url = u;
        secrets[k] = meta;
      }
  }

  if (errors.length > 0) return { valid: false, errors, warnings, raw };

  const manifest: Manifest = {
    schema: SUPPORTED_SCHEMA,
    package: { name: name as string, kind, keywords },
    run: { command, transport, cwd, env },
    install: { steps, net: installNet },
    ports: { net, read, write, env: envPorts, exec },
    secrets,
  };
  if (version !== undefined) manifest.package.version = version;
  if (description !== undefined) manifest.package.description = description;
  if (license !== undefined) manifest.package.license = license;
  if (homepage !== undefined) manifest.package.homepage = homepage;
  if (runtime !== undefined) manifest.run.runtime = runtime;
  if (port !== undefined) manifest.run.port = port;
  return { valid: true, errors, warnings, manifest, raw };
}

// ---------------------------------------------------------------- risk (§6)

const HOME_ROOTS = new Set(["$HOME", "$HOME/", "~", "~/", "/"]);
const CREDENTIAL_SEGMENTS = new Set([".ssh", ".aws", ".gnupg", ".kube", ".docker", ".netrc", ".env"]);

function hasCredentialSegment(path: string): boolean {
  const segs = path.split("/").filter((s) => s !== "");
  return segs.some((s, i) => CREDENTIAL_SEGMENTS.has(s) || (s === ".config" && segs[i + 1] === "gh"));
}

function isWorkspaceWrite(path: string): boolean {
  if (path === "$WORKSPACE" || path.startsWith("$WORKSPACE/")) return true;
  return !(path.startsWith("/") || path.startsWith("$") || path.startsWith("~"));
}

/** Itemized risk points, one entry per rule that fired, sorted by code. */
export function riskBreakdown(m: Manifest, opts: { inferred?: boolean } = {}): RiskItem[] {
  const items: RiskItem[] = [];
  const add = (code: RiskCode, points: number) => {
    if (points > 0) items.push({ code, points });
  };
  const { net, read, write, env } = m.ports;
  if (net.includes("*")) add("net-unrestricted", 40);
  add("net-host", Math.min(20, 5 * net.filter((e) => e !== "*").length));
  if (read.some((p) => HOME_ROOTS.has(p))) add("read-home", 40);
  if ([...read, ...write].some(hasCredentialSegment)) add("credential-path", 50);
  if (write.some(isWorkspaceWrite)) add("write-workspace", 10);
  if (write.some((p) => HOME_ROOTS.has(p))) add("write-home", 40);
  add("env-secret", Math.min(20, 5 * env.length));
  if (m.run.runtime === "binary" || m.run.runtime === "docker") add("opaque-runtime", 10);
  if (m.install.net?.includes("*")) add("install-net-unrestricted", 10);
  if (opts.inferred) add("inferred", 15);
  return items.sort((a, b) => (a.code < b.code ? -1 : a.code > b.code ? 1 : 0));
}

export function gradeFor(score: number): Grade {
  if (score < 10) return "A";
  if (score < 25) return "B";
  if (score < 45) return "C";
  if (score < 70) return "D";
  return "F";
}

export function computeRisk(m: Manifest, opts: { inferred?: boolean } = {}): Risk {
  const items = riskBreakdown(m, opts);
  const score = items.reduce((n, i) => n + i.points, 0);
  return { score, grade: gradeFor(score), reasons: items.map((i) => i.code) };
}

/** Plain-English explanation of a risk code, for the package page. */
export function explainRisk(item: RiskItem, m: Manifest): string {
  const n = (count: number, word: string) => `${count} ${word}${count === 1 ? "" : "s"}`;
  switch (item.code) {
    case "net-unrestricted":
      return "Can connect to any host on the internet while running.";
    case "net-host":
      return `Can connect to ${n(m.ports.net.filter((e) => e !== "*").length, "specific host")} while running.`;
    case "read-home":
      return "Can read your entire home directory (or the whole filesystem).";
    case "credential-path":
      return "Asks for access to a credential location such as ~/.ssh, ~/.aws, ~/.kube or a .env file.";
    case "write-workspace":
      return "Can create, change or delete files in the folder you give it.";
    case "write-home":
      return "Can write anywhere in your home directory (or the whole filesystem).";
    case "env-secret":
      return `Receives ${n(m.ports.env.length, "environment variable")} (tokens, keys) from your machine.`;
    case "opaque-runtime":
      return `Runs a prebuilt ${m.run.runtime === "docker" ? "container image" : "binary"} that isn't built from readable source at install time.`;
    case "install-net-unrestricted":
      return "Has unrestricted network access while installing.";
    case "inferred":
      return "Has no gitport.toml or curated overlay; its permissions were guessed.";
  }
}

export async function sha256Hex(text: string): Promise<string> {
  const buf = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");
}
