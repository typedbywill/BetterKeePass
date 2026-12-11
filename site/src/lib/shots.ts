import { getImage } from 'astro:assets';
import type { Locale } from '../i18n';

const images = import.meta.glob<{ default: ImageMetadata }>('../assets/shots/*.webp', { eager: true });
export async function shot(name: string, locale: Locale) {
  const make = async (mode: string) => {
    const src = images[`../assets/shots/${name}-${locale}-${mode}.webp`].default;
    const widths = [480, 800, 1200, 1600].filter(width => width < src.width).concat(src.width);
    const variants = await Promise.all(widths.map(width => getImage({ src, width, format: 'webp' })));
    return { src, url: variants[variants.length - 1].src, srcset: variants.map((image, i) => `${image.src} ${widths[i]}w`).join(', ') };
  };
  return { light: await make('light'), dark: await make('dark') };
}
