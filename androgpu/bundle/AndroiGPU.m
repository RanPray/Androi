// SPDX-License-Identifier: GPL-3.0-or-later
// androgpu: Androi's own Metal driver, loaded by iOS's Metal for the IOAcceleratorES service
// androk publishes (MetalPluginName AndroiGPU, MetalPluginClassName AndroiMetalDevice).
// IOGPU.framework does the generic part (buffers, queues, command buffer submission through the
// accelerator's user clients, which androk serves); this bundle adds the GPU's own part.
#import <Foundation/Foundation.h>
#import <os/log.h>
#include <stdio.h>

// IOGPU is private: the SDK has no header, so the one class needed is declared here, as the
// firmware's class-dump shows it (iOS 18: IOGPUMetalDevice : _MTLDevice).
@interface IOGPUMetalDevice : NSObject
- (id)initWithAcceleratorPort:(unsigned int)port;
@end

@interface AndroiDevice : IOGPUMetalDevice
@end

@implementation AndroiDevice
- (NSString *)name { return @"Androi GPU"; }
@end

// Loading steps, written to stderr as well (os_log may be filtered).
#define TRACE(...) do { fprintf(stderr, "androgpu: " __VA_ARGS__); fputc('\n', stderr); os_log(OS_LOG_DEFAULT, "androgpu: " __VA_ARGS__); } while (0)

__attribute__((constructor)) static void loaded(void) { TRACE("bundle loaded"); }

// The principal class: a factory, as AGXPrincipalDevice is for Apple's drivers.
@interface AndroiMetalDevice : NSObject
@end

@implementation AndroiMetalDevice
+ (void)load { TRACE("+load"); }
+ (void)initialize { TRACE("+initialize"); }
- (id)init { TRACE("init without a port"); return [super init]; }
- (id)initWithAcceleratorPort:(unsigned int)port {
    TRACE("device for accelerator port %u", port);
    id d = [[AndroiDevice alloc] initWithAcceleratorPort:port];
    TRACE("IOGPUMetalDevice init -> %p", d);
    return d;
}
@end
