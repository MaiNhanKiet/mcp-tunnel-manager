import * as React from "react";
import * as SwitchPrimitives from "@radix-ui/react-switch";
import { cn } from "@/lib/utils";
export function Switch({className,...props}:React.ComponentProps<typeof SwitchPrimitives.Root>) {
  return <SwitchPrimitives.Root data-slot="switch" className={cn("peer inline-flex h-6.5 w-11.5 shrink-0 cursor-pointer items-center rounded-full border-2 border-transparent bg-input transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring/60 data-[state=checked]:bg-primary disabled:cursor-not-allowed disabled:opacity-50",className)} {...props}>
    <SwitchPrimitives.Thumb className="pointer-events-none block size-5 rounded-full bg-white shadow-sm transition-transform data-[state=checked]:translate-x-5 data-[state=unchecked]:translate-x-0.5" />
  </SwitchPrimitives.Root>;
}
