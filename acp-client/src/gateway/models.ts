// Gives pi the models of the person's gateway. acp-client starts pi with it (`--extension`) and writes the list.
import { readFileSync } from "node:fs";

export default function (pi: any) {
  const { provider, ...config } = JSON.parse(readFileSync(process.env.III_PI_MODELS ?? "", "utf8"));
  pi.registerProvider(provider, config);
}
