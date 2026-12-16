// SPDX-License-Identifier: GPL-3.0-or-later
// androgpu: Androi's own Metal driver, loaded by iOS's Metal for the IOAcceleratorES service
// androk publishes (MetalPluginName AndroiGPU, MetalPluginClassName AndroiMetalDevice).
// IOGPU.framework does the generic part (buffers, queues, command buffer submission through the
// accelerator's user clients, which androk serves); this bundle adds the GPU's own part.
#import <Foundation/Foundation.h>
#import <os/log.h>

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

// The principal class: a factory, as AGXPrincipalDevice is for Apple's drivers.
@interface AndroiMetalDevice : NSObject
@end

@implementation AndroiMetalDevice
- (id)initWithAcceleratorPort:(unsigned int)port {
    os_log(OS_LOG_DEFAULT, "androgpu: device for accelerator port %u", port);
    id d = [[AndroiDevice alloc] initWithAcceleratorPort:port];
    os_log(OS_LOG_DEFAULT, "androgpu: IOGPUMetalDevice init -> %p", d);
    return d;
}
@end
