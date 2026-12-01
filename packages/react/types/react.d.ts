// Minimal compile-time React type definitions used only while compiling
// `@pact-toolbox/react` itself (not shipped in dist/; consumers resolve React's
// own `@types/react`).
declare module "react" {
  export type ReactNode =
    | ReactElement
    | string
    | number
    | boolean
    | null
    | undefined
    | Iterable<ReactNode>;

  export interface ReactElement<P = unknown> {
    readonly type: unknown;
    readonly props: P;
    readonly key: string | null;
  }

  export type CSSProperties = Record<string, string | number | undefined>;
  export type DependencyList = readonly unknown[];
  export type SetStateAction<S> = S | ((prevState: S) => S);
  export type Dispatch<A> = (value: A) => void;
  export interface RefObject<T> {
    current: T;
  }
  export interface Context<T> {
    Provider: (props: { value: T; children?: ReactNode }) => ReactElement | null;
  }

  export function createContext<T>(defaultValue: T): Context<T>;
  export function useContext<T>(context: Context<T>): T;
  export function useState<S>(initialState: S | (() => S)): [S, Dispatch<SetStateAction<S>>];
  export function useRef<T>(initialValue: T): RefObject<T>;
  export function useEffect(effect: () => void | (() => void), deps?: DependencyList): void;
  export function useMemo<T>(factory: () => T, deps: DependencyList): T;
  export function useCallback<T extends (...args: never[]) => unknown>(callback: T, deps: DependencyList): T;
  export function useSyncExternalStore<Snapshot>(
    subscribe: (onStoreChange: () => void) => () => void,
    getSnapshot: () => Snapshot,
    getServerSnapshot?: () => Snapshot,
  ): Snapshot;
  export const Fragment: unique symbol;
  export function createElement(
    type: unknown,
    props?: Record<string, unknown> | null,
    ...children: ReactNode[]
  ): ReactElement;
}
