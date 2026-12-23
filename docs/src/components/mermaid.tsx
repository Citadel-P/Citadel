import { ImageZoom } from 'fumadocs-ui/components/image-zoom';
import { parse, render } from 'pele';
import { useId } from 'react';

function Diagram({ svg }: { svg: string }) {
  return (
    <ImageZoom>
      <span className="block" dangerouslySetInnerHTML={{ __html: svg }} />
    </ImageZoom>
  );
}

// Render repository-authored diagrams during static export. Keep the SVG IDs
// distinct across diagrams and their desktop and mobile layouts.
export function Mermaid({ chart }: { chart: string }) {
  const idPrefix = useId().replace(/[^a-zA-Z0-9_-]/g, '');
  const model = parse(chart);
  const options = { links: false, images: false };
  const wide = render(model, { ...options, idPrefix });
  const narrow = wide.width > 320 && render(model, { ...options, idPrefix: idPrefix + '-small', maxWidth: 320 });

  return (
    <figure data-diagram="mermaid" className="not-prose @container my-6">
      {narrow && narrow.width < wide.width ? (
        <>
          <div className="@max-[640px]:hidden">
            <Diagram svg={wide.svg} />
          </div>
          <div className="@min-[640px]:hidden">
            <Diagram svg={narrow.svg} />
          </div>
        </>
      ) : (
        <Diagram svg={wide.svg} />
      )}
    </figure>
  );
}
