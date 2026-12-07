import { ArchitectureDiagram } from './ArchitectureDiagram';
import { BenchmarksSection } from './BenchmarksSection';
import { ChainwebRevolutionSection } from './ChainwebRevolutionSection';
import { FinalCtaFooter } from './FinalCtaFooter';
import { HeroSection } from './HeroSection';
import { InspectorShowcaseSection } from './InspectorShowcaseSection';
import { PlaygroundEditorsSection } from './PlaygroundEditorsSection';
import { ProofStrip } from './ProofStrip';
import { SdkStackSection } from './SdkStackSection';
import { StartersShowcaseSection } from './StartersShowcaseSection';
import { WorkflowSurfacesSection } from './WorkflowSurfacesSection';

export function LandingPage() {
  return (
    <main className="kda-landing">
      <HeroSection />
      <ProofStrip />
      <WorkflowSurfacesSection />
      <PlaygroundEditorsSection />
      <StartersShowcaseSection />
      <SdkStackSection />
      <InspectorShowcaseSection />
      <ArchitectureDiagram />
      <BenchmarksSection />
      <ChainwebRevolutionSection />
      <FinalCtaFooter />
    </main>
  );
}
