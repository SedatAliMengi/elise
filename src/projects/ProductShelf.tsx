import { AnimatePresence, motion, Reorder } from "motion/react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Product, ProductStatus } from "../lib/types";

/**
 * Products: a strip along the bottom of the Projects view. Each is a small
 * card with a tag (Not Ready / Live); press one and a note opens above it.
 * The note saves itself while you type.
 */

const EASE = [0.22, 1, 0.36, 1] as const;
const MOVE = { duration: 0.35, ease: EASE };
const PANEL_W = 400;
const EDGE = 18;
const FOLD_KEY = "elise-products-folded";
export const MAX_PRODUCTS = 24;
const MAX_NOTE = 20000;
export const PRODUCT_STATUS: Record<ProductStatus, string> = { not_ready: "Not Ready", live: "Live" };

export interface ProductActions {
  add: (name: string) => void;
  update: (id: string, patch: Partial<Pick<Product, "name" | "status">>) => void;
  setNote: (id: string, note: string) => void;
  remove: (id: string) => void;
  /** Called while dragging (new order) and once more when the drag ends (`commit`). */
  reorder: (ids: string[], commit: boolean) => void;
}

interface Props {
  products: Product[];
  actions: ProductActions;
  /** The open product's id, if one is open. */
  openId: string | null;
  /** Something else is open: step back. */
  dim: boolean;
  onOpen: (id: string | null) => void;
}

const readFold = () => {
  try {
    return localStorage.getItem(FOLD_KEY) === "1";
  } catch {
    return false;
  }
};

export default function ProductShelf({ products, actions, openId, dim, onOpen }: Props) {
  const shelfRef = useRef<HTMLDivElement>(null);
  const rowRef = useRef<HTMLUListElement>(null);
  const [folded, setFolded] = useState(readFold);
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState("");
  const [left, setLeft] = useState(EDGE);
  /** A drag ends with a click on the card; that one must not open it. */
  const dragged = useRef(false);
  const latest = useRef(products);
  latest.current = products;
  const open = products.find((p) => p.id === openId) ?? null;
  const live = products.filter((p) => p.status === "live").length;

  // The note opens above its card, but never past the window's edge.
  useEffect(() => {
    if (!openId) return;
    const place = () => {
      const shelf = shelfRef.current;
      const chip = shelf?.querySelector(`[data-product="${openId}"]`);
      if (!shelf || !chip) return;
      chip.scrollIntoView({ block: "nearest", inline: "nearest" });
      const s = shelf.getBoundingClientRect();
      setLeft(Math.max(EDGE, Math.min(chip.getBoundingClientRect().left - s.left, s.width - EDGE - PANEL_W)));
    };
    place();
    window.addEventListener("resize", place);
    return () => window.removeEventListener("resize", place);
  }, [openId]);

  const fold = () => {
    if (!folded && open) onOpen(null);
    setFolded(!folded);
    try {
      localStorage.setItem(FOLD_KEY, folded ? "" : "1");
    } catch {
      /* only remembered for now */
    }
  };

  const add = () => {
    const n = name.trim();
    if (!n) return;
    setName("");
    setAdding(false);
    actions.add(n);
  };

  return (
    <div className={`products ${dim ? "dim" : ""} ${folded ? "folded" : ""}`} ref={shelfRef}>
      <button className="products__title" onClick={fold} title={folded ? "Show the products" : "Fold the products away"}>
        <h3>Products</h3>
        <span>{products.length === 0 ? "none yet" : `${live} of ${products.length} live`}</span>
        <i aria-hidden>{folded ? "▴" : "▾"}</i>
      </button>

      {!folded && (
        <>
          <Reorder.Group
            as="ul"
            axis="x"
            ref={rowRef}
            values={products.map((p) => p.id)}
            onReorder={(ids: string[]) => actions.reorder(ids, false)}
            className="products__row"
            layoutScroll
            onWheel={(e) => rowRef.current && (rowRef.current.scrollLeft += e.deltaY + e.deltaX)}
          >
            <AnimatePresence initial={false}>
              {products.map((p) => (
                <Reorder.Item
                  as="li"
                  key={p.id}
                  value={p.id}
                  data-product={p.id}
                  drag={openId ? false : "x"}
                  className={`product is-${p.status} ${p.id === openId ? "open" : ""}`}
                  title={`${p.name}: press to write, drag to reorder`}
                  initial={{ opacity: 0, scale: 0.85 }}
                  animate={{ opacity: 1, scale: 1 }}
                  exit={{ opacity: 0, scale: 0.85, transition: { duration: 0.15 } }}
                  transition={MOVE}
                  onDragStart={() => (dragged.current = true)}
                  onDragEnd={() => {
                    setTimeout(() => (dragged.current = false), 0);
                    actions.reorder(latest.current.map((x) => x.id), true);
                  }}
                  onClick={() => !dragged.current && onOpen(p.id === openId ? null : p.id)}
                >
                  <span className="product__name">{p.name}</span>
                  {p.note.trim() && <span className="product__has" title="Has a note" />}
                  <span className="product__tag">{PRODUCT_STATUS[p.status]}</span>
                </Reorder.Item>
              ))}
            </AnimatePresence>
          </Reorder.Group>

          {adding ? (
            <div className="products__form">
              <input
                className="input"
                autoFocus
                placeholder="Product name"
                value={name}
                maxLength={40}
                onChange={(e) => setName(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") add();
                  if (e.key === "Escape") {
                    e.stopPropagation();
                    setName("");
                    setAdding(false);
                  }
                }}
              />
              <button className="btn primary" onClick={add} disabled={!name.trim()}>
                Add
              </button>
              <button className="btn ghost icon" onClick={() => setAdding(false)} title="Cancel">
                ✕
              </button>
            </div>
          ) : (
            <button
              className="btn ghost products__add"
              onClick={() => {
                onOpen(null);
                setAdding(true);
              }}
              disabled={products.length >= MAX_PRODUCTS}
              title={products.length >= MAX_PRODUCTS ? `At most ${MAX_PRODUCTS} products` : "Add a product"}
            >
              + Product
            </button>
          )}
        </>
      )}

      {/* No exit animation on purpose: two notes must never be on screen at once, or Delete could hit the wrong one. */}
      {open && <ProductPanel key={open.id} product={open} left={left} actions={actions} onClose={() => onOpen(null)} />}
    </div>
  );
}

function ProductPanel({ product: p, left, actions, onClose }: { product: Product; left: number; actions: ProductActions; onClose: () => void }) {
  const [name, setName] = useState(p.name);
  const [note, setNote] = useState(p.note);
  const [confirm, setConfirm] = useState(false);
  const areaRef = useRef<HTMLTextAreaElement>(null);

  // ----- the note saves itself: shortly after typing stops, and always on the way out -----
  const pending = useRef<string | null>(null);
  const timer = useRef<number | undefined>(undefined);
  const save = useRef(actions.setNote);
  save.current = actions.setNote;
  const flush = useCallback(() => {
    clearTimeout(timer.current);
    if (pending.current === null) return;
    save.current(p.id, pending.current);
    pending.current = null;
  }, [p.id]);
  useEffect(() => {
    window.addEventListener("blur", flush);
    return () => {
      window.removeEventListener("blur", flush);
      flush();
    };
  }, [flush]);

  useEffect(() => {
    const t = setTimeout(() => {
      const a = areaRef.current;
      a?.focus();
      a?.setSelectionRange(a.value.length, a.value.length);
    }, 200);
    return () => clearTimeout(t);
  }, []);

  useEffect(() => {
    if (!confirm) return;
    const t = setTimeout(() => setConfirm(false), 3000);
    return () => clearTimeout(t);
  }, [confirm]);

  const commitName = () => {
    const n = name.trim();
    if (n && n !== p.name) actions.update(p.id, { name: n });
    setName(n || p.name);
  };

  return (
    <motion.div
      className={`product-panel is-${p.status}`}
      style={{ left, width: PANEL_W }}
      initial={{ opacity: 0, y: 14 }}
      animate={{ opacity: 1, y: 0 }}
      transition={MOVE}
    >
      <div className="product-panel__head">
        <input
          className="product-panel__name"
          value={name}
          maxLength={40}
          aria-label="Product name"
          title="Click to rename"
          onChange={(e) => setName(e.target.value)}
          onBlur={commitName}
          onKeyDown={(e) => e.key === "Enter" && areaRef.current?.focus()}
        />
        <button className="btn ghost icon" onClick={onClose} title="Close (Esc)">
          ✕
        </button>
      </div>
      <div className="product-panel__tags">
        {(Object.keys(PRODUCT_STATUS) as ProductStatus[]).map((st) => (
          <button key={st} className={`product-panel__chip ${st} ${p.status === st ? "on" : ""}`} onClick={() => p.status !== st && actions.update(p.id, { status: st })} aria-pressed={p.status === st}>
            <i />
            {PRODUCT_STATUS[st]}
          </button>
        ))}
      </div>
      <textarea
        ref={areaRef}
        className="product-panel__note"
        placeholder={`Write anything about ${p.name}…`}
        value={note}
        maxLength={MAX_NOTE}
        spellCheck={false}
        onChange={(e) => {
          setNote(e.target.value);
          pending.current = e.target.value;
          clearTimeout(timer.current);
          timer.current = window.setTimeout(flush, 400);
        }}
        onBlur={flush}
      />
      <div className="product-panel__foot">
        <span>Saves as you type</span>
        <button
          className={`pcard__tool danger ${confirm ? "sure" : ""}`}
          onClick={() => {
            if (!confirm) return setConfirm(true);
            clearTimeout(timer.current);
            pending.current = null;
            actions.remove(p.id);
          }}
        >
          {confirm ? "Really delete?" : "Delete"}
        </button>
      </div>
    </motion.div>
  );
}
