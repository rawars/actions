import type { ComponentProps } from 'react'
import { Dialog as Primitive } from 'radix-ui'
import { X } from 'lucide-react'
import { cn } from '@/lib/utils'
export function Dialog(props:ComponentProps<typeof Primitive.Root>){return <Primitive.Root {...props}/>}
export function DialogTrigger(props:ComponentProps<typeof Primitive.Trigger>){return <Primitive.Trigger {...props}/>}
export function DialogTitle(props:ComponentProps<typeof Primitive.Title>){return <Primitive.Title className="dialog-title" {...props}/>}
export function DialogDescription(props:ComponentProps<typeof Primitive.Description>){return <Primitive.Description className="dialog-description" {...props}/>}
export function DialogContent({children,className,...props}:ComponentProps<typeof Primitive.Content>){return <Primitive.Portal><Primitive.Overlay className="dialog-overlay"/><Primitive.Content {...props} className={cn('dialog-content',className)}>{children}<Primitive.Close className="dialog-close" aria-label="Cerrar información"><X size={18}/></Primitive.Close></Primitive.Content></Primitive.Portal>}
