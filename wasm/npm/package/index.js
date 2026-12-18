import { createEngine } from "./engine.js";
import module from "./module.js";
import * as operations from "./operations.js";

export {
  ErgodisError, ErgodisInputError, ErgodisLimitError, ErgodisTypeError, ErgodisUnsupportedError,
} from "./errors.js";
export { LeastCosts, Reachable } from "./operations.js";

const solve = createEngine(module);

const direct = (operation) => (...input) => {
  const { request, read } = operation(...input);
  return read(solve(request));
};

export const assign = direct(operations.assign);
export const select = direct(operations.select);
export const smt = direct(operations.smt);
export const reachable = direct(operations.reachable);
export const leastCosts = direct(operations.leastCosts);
