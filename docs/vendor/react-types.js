// Compact React 18 + JSX TypeScript definitions injected into Monaco Editor
// for zero-false-positive TSX type-checking and full React/JSX IntelliSense.

export const REACT_DTS = `
declare namespace React {
  type Key = string | number;
  type ReactText = string | number;
  type ReactChild = ReactElement | ReactText;
  type ReactNode = ReactChild | ReactFragment | boolean | null | undefined | ReadonlyArray<ReactNode>;
  type ReactFragment = Iterable<ReactNode>;

  interface ReactElement<P = any, T extends string | JSXElementConstructor<any> = string | JSXElementConstructor<any>> {
    type: T;
    props: P;
    key: Key | null;
  }

  type JSXElementConstructor<P> = ((props: P) => ReactElement<any, any> | null) | (new (props: P) => Component<P, any>);
  type FC<P = {}> = (props: P & { children?: ReactNode }) => ReactElement<any, any> | null;
  type PropsWithChildren<P = unknown> = P & { children?: ReactNode };

  interface RefObject<T> { readonly current: T | null; }
  interface MutableRefObject<T> { current: T; }
  type Ref<T> = ((instance: T | null) => void) | RefObject<T> | null;

  type SetStateAction<S> = S | ((prevState: S) => S);
  type Dispatch<A> = (value: A) => void;
  type DependencyList = readonly unknown[];
  type EffectCallback = () => void | (() => void);

  interface SyntheticEvent<T = Element, E = Event> {
    bubbles: boolean;
    cancelable: boolean;
    currentTarget: EventTarget & T;
    defaultPrevented: boolean;
    nativeEvent: E;
    target: EventTarget;
    type: string;
    preventDefault(): void;
    stopPropagation(): void;
  }

  interface FormEvent<T = Element> extends SyntheticEvent<T> {}
  interface ChangeEvent<T = Element> extends SyntheticEvent<T> {
    target: EventTarget & T;
  }
  interface MouseEvent<T = Element, E = globalThis.MouseEvent> extends SyntheticEvent<T, E> {
    altKey: boolean;
    button: number;
    clientX: number;
    clientY: number;
    ctrlKey: boolean;
    metaKey: boolean;
    shiftKey: boolean;
  }
  interface KeyboardEvent<T = Element> extends SyntheticEvent<T, globalThis.KeyboardEvent> {
    altKey: boolean;
    code: string;
    ctrlKey: boolean;
    key: string;
    metaKey: boolean;
    shiftKey: boolean;
  }

  type FormEventHandler<T = Element> = (event: FormEvent<T>) => void;
  type ChangeEventHandler<T = Element> = (event: ChangeEvent<T>) => void;
  type MouseEventHandler<T = Element> = (event: MouseEvent<T>) => void;
  type KeyboardEventHandler<T = Element> = (event: KeyboardEvent<T>) => void;

  interface CSSProperties {
    [key: string]: string | number | undefined;
    alignItems?: string;
    background?: string;
    backgroundColor?: string;
    border?: string;
    borderColor?: string;
    borderRadius?: string | number;
    bottom?: string | number;
    boxShadow?: string;
    color?: string;
    cursor?: string;
    display?: string;
    flex?: string | number;
    flexDirection?: "row" | "column" | "row-reverse" | "column-reverse";
    flexWrap?: "nowrap" | "wrap" | "wrap-reverse";
    fontFamily?: string;
    fontSize?: string | number;
    fontWeight?: string | number;
    gap?: string | number;
    gridTemplateColumns?: string;
    height?: string | number;
    justifyContent?: string;
    left?: string | number;
    lineHeight?: string | number;
    margin?: string | number;
    marginBottom?: string | number;
    marginLeft?: string | number;
    marginRight?: string | number;
    marginTop?: string | number;
    maxHeight?: string | number;
    maxWidth?: string | number;
    minHeight?: string | number;
    minWidth?: string | number;
    opacity?: number;
    overflow?: string;
    padding?: string | number;
    position?: "static" | "relative" | "absolute" | "fixed" | "sticky";
    right?: string | number;
    textAlign?: "left" | "center" | "right" | "justify";
    textDecoration?: string;
    top?: string | number;
    transform?: string;
    transition?: string;
    width?: string | number;
    zIndex?: number;
  }

  interface Attributes { key?: Key | null; }
  interface ClassAttributes<T> extends Attributes { ref?: Ref<T>; }

  interface DOMAttributes<T> {
    children?: ReactNode;
    dangerouslySetInnerHTML?: { __html: string };
    onClick?: MouseEventHandler<T>;
    onDoubleClick?: MouseEventHandler<T>;
    onMouseEnter?: MouseEventHandler<T>;
    onMouseLeave?: MouseEventHandler<T>;
    onChange?: ChangeEventHandler<T>;
    onInput?: FormEventHandler<T>;
    onSubmit?: FormEventHandler<T>;
    onFocus?: FormEventHandler<T>;
    onBlur?: FormEventHandler<T>;
    onKeyDown?: KeyboardEventHandler<T>;
    onKeyUp?: KeyboardEventHandler<T>;
  }

  interface HTMLAttributes<T> extends ClassAttributes<T>, DOMAttributes<T> {
    id?: string;
    className?: string;
    style?: CSSProperties;
    title?: string;
    role?: string;
    tabIndex?: number;
    hidden?: boolean;
    dir?: string;
    lang?: string;
    draggable?: boolean;
    contentEditable?: boolean | "inherit";
    placeholder?: string;
    [dataAttr: \`data-\${string}\`]: string | number | boolean | undefined;
    [ariaAttr: \`aria-\${string}\`]: string | number | boolean | undefined;
  }

  interface InputHTMLAttributes<T> extends HTMLAttributes<T> {
    type?: string;
    value?: string | number | readonly string[];
    defaultValue?: string | number | readonly string[];
    checked?: boolean;
    defaultChecked?: boolean;
    disabled?: boolean;
    readOnly?: boolean;
    required?: boolean;
    name?: string;
    min?: number | string;
    max?: number | string;
    step?: number | string;
    autoFocus?: boolean;
    autoComplete?: string;
  }

  interface ButtonHTMLAttributes<T> extends HTMLAttributes<T> {
    type?: "button" | "submit" | "reset";
    disabled?: boolean;
    name?: string;
    value?: string | number;
  }

  interface SelectHTMLAttributes<T> extends HTMLAttributes<T> {
    value?: string | number | readonly string[];
    defaultValue?: string | number;
    disabled?: boolean;
    multiple?: boolean;
    name?: string;
  }

  interface OptionHTMLAttributes<T> extends HTMLAttributes<T> {
    value?: string | number;
    disabled?: boolean;
    label?: string;
    selected?: boolean;
  }

  interface TextareaHTMLAttributes<T> extends HTMLAttributes<T> {
    value?: string;
    defaultValue?: string;
    rows?: number;
    cols?: number;
    disabled?: boolean;
    readOnly?: boolean;
    name?: string;
  }

  interface AnchorHTMLAttributes<T> extends HTMLAttributes<T> {
    href?: string;
    target?: string;
    rel?: string;
    download?: any;
  }

  interface ImgHTMLAttributes<T> extends HTMLAttributes<T> {
    src?: string;
    alt?: string;
    width?: number | string;
    height?: number | string;
    loading?: "eager" | "lazy";
  }

  interface LabelHTMLAttributes<T> extends HTMLAttributes<T> {
    htmlFor?: string;
  }

  interface FormHTMLAttributes<T> extends HTMLAttributes<T> {
    action?: string;
    method?: string;
    noValidate?: boolean;
  }

  interface SVGAttributes<T> extends HTMLAttributes<T> {
    viewBox?: string;
    width?: number | string;
    height?: number | string;
    fill?: string;
    stroke?: string;
    strokeWidth?: number | string;
    d?: string;
    cx?: number | string;
    cy?: number | string;
    r?: number | string;
    x?: number | string;
    y?: number | string;
    rx?: number | string;
    ry?: number | string;
  }

  class Component<P = {}, S = {}> {
    props: Readonly<P> & Readonly<{ children?: ReactNode }>;
    state: Readonly<S>;
    constructor(props: P);
    setState(state: Partial<S> | ((prev: Readonly<S>, props: Readonly<P>) => Partial<S> | null)): void;
    render(): ReactNode;
  }

  const Fragment: FC<{ children?: ReactNode }>;
  function createElement<P extends {}>(type: string | JSXElementConstructor<P>, props?: P | null, ...children: ReactNode[]): ReactElement<P>;
  function useState<S>(initialState: S | (() => S)): [S, Dispatch<SetStateAction<S>>];
  function useState<S = undefined>(): [S | undefined, Dispatch<SetStateAction<S | undefined>>];
  function useEffect(effect: EffectCallback, deps?: DependencyList): void;
  function useLayoutEffect(effect: EffectCallback, deps?: DependencyList): void;
  function useMemo<T>(factory: () => T, deps: DependencyList | undefined): T;
  function useCallback<T extends Function>(callback: T, deps: DependencyList): T;
  function useRef<T>(initialValue: T): MutableRefObject<T>;
  function useRef<T>(initialValue: T | null): RefObject<T>;
  function useRef<T = undefined>(): MutableRefObject<T | undefined>;
  function useReducer<R extends (state: any, action: any) => any>(reducer: R, initialState: any): [any, Dispatch<any>];
  function createContext<T>(defaultValue: T): { Provider: FC<{ value: T; children?: ReactNode }>; Consumer: any };
  function useContext<T>(context: { Provider: FC<{ value: T; children?: ReactNode }> }): T;
  function memo<P extends object>(Component: FC<P>): FC<P>;
  function forwardRef<T, P = {}>(render: (props: P, ref: Ref<T>) => ReactElement | null): FC<P & { ref?: Ref<T> }>;
  function useId(): string;
  function useTransition(): [boolean, (callback: () => void) => void];
  function useDeferredValue<T>(value: T): T;
}

declare module "react" {
  export = React;
}

declare module "react-dom/client" {
  export interface Root {
    render(children: React.ReactNode): void;
    unmount(): void;
  }
  export function createRoot(container: Element | DocumentFragment): Root;
}

declare namespace JSX {
  interface Element extends React.ReactElement<any, any> {}
  interface ElementAttributesProperty { props: {}; }
  interface ElementChildrenAttribute { children: {}; }
  interface IntrinsicAttributes extends React.Attributes {}
  interface IntrinsicClassAttributes<T> extends React.ClassAttributes<T> {}
  interface IntrinsicElements {
    div: React.HTMLAttributes<HTMLDivElement>;
    span: React.HTMLAttributes<HTMLSpanElement>;
    p: React.HTMLAttributes<HTMLParagraphElement>;
    h1: React.HTMLAttributes<HTMLHeadingElement>;
    h2: React.HTMLAttributes<HTMLHeadingElement>;
    h3: React.HTMLAttributes<HTMLHeadingElement>;
    h4: React.HTMLAttributes<HTMLHeadingElement>;
    h5: React.HTMLAttributes<HTMLHeadingElement>;
    h6: React.HTMLAttributes<HTMLHeadingElement>;
    header: React.HTMLAttributes<HTMLElement>;
    footer: React.HTMLAttributes<HTMLElement>;
    main: React.HTMLAttributes<HTMLElement>;
    section: React.HTMLAttributes<HTMLElement>;
    article: React.HTMLAttributes<HTMLElement>;
    aside: React.HTMLAttributes<HTMLElement>;
    nav: React.HTMLAttributes<HTMLElement>;
    ul: React.HTMLAttributes<HTMLUListElement>;
    ol: React.HTMLAttributes<HTMLOListElement>;
    li: React.HTMLAttributes<HTMLLIElement>;
    a: React.AnchorHTMLAttributes<HTMLAnchorElement>;
    img: React.ImgHTMLAttributes<HTMLImageElement>;
    button: React.ButtonHTMLAttributes<HTMLButtonElement>;
    input: React.InputHTMLAttributes<HTMLInputElement>;
    textarea: React.TextareaHTMLAttributes<HTMLTextAreaElement>;
    select: React.SelectHTMLAttributes<HTMLSelectElement>;
    option: React.OptionHTMLAttributes<HTMLOptionElement>;
    label: React.LabelHTMLAttributes<HTMLLabelElement>;
    form: React.FormHTMLAttributes<HTMLFormElement>;
    table: React.HTMLAttributes<HTMLTableElement>;
    thead: React.HTMLAttributes<HTMLTableSectionElement>;
    tbody: React.HTMLAttributes<HTMLTableSectionElement>;
    tr: React.HTMLAttributes<HTMLTableRowElement>;
    th: React.HTMLAttributes<HTMLTableCellElement>;
    td: React.HTMLAttributes<HTMLTableCellElement>;
    strong: React.HTMLAttributes<HTMLElement>;
    em: React.HTMLAttributes<HTMLElement>;
    small: React.HTMLAttributes<HTMLElement>;
    code: React.HTMLAttributes<HTMLElement>;
    pre: React.HTMLAttributes<HTMLPreElement>;
    br: React.HTMLAttributes<HTMLBRElement>;
    hr: React.HTMLAttributes<HTMLHRElement>;
    svg: React.SVGAttributes<SVGSVGElement>;
    path: React.SVGAttributes<SVGPathElement>;
    circle: React.SVGAttributes<SVGCircleElement>;
    rect: React.SVGAttributes<SVGRectElement>;
    g: React.SVGAttributes<SVGGElement>;
    [elemName: string]: React.HTMLAttributes<HTMLElement>;
  }
}
`;
